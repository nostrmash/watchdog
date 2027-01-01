//! What happens after the concurrency gate: relay reads and publications a
//! command asked for, each recorded in its own gated step.

use super::*;

impl MarmotSender {
    /// Runs the command inside the gate, then performs the relay work its
    /// result asks for and returns the projected response.
    pub(super) async fn process_command(&self, project: &str, storage_key: [u8; 32], mut command: Command, legacy_fixture: bool) -> Result<Response> {
        let sql = self.sql.clone();
        let allow_loopback = self.allow_loopback;
        let project = project.to_owned();
        let project_for_gate = project.clone();
        let operation = command.operation_id.clone().or_else(|| command.operation_id_camel.clone());
        let inspection = command.op == "inspect_operation";
        let readiness = command.op == "readiness";
        if command.op == "roster_prepare" && command.members.is_empty()
            && (command.fault.is_none() || legacy_fixture)
        {
            if let Err(detail) = self.discover_roster_packages(&project, storage_key, &mut command).await {
                if legacy_fixture {
                    return Response::error(sanitize(&detail), 400);
                }
                let failure = GateFailure::at(Stage::AuthorizeConversation)(detail).classified();
                return failure_response(&project, operation.as_deref(), 400, failure);
            }
        }
        let gate = self
            .state
            .block_concurrency_while(async move {
                Ok(execute(&sql, storage_key, allow_loopback, &project_for_gate, command).await)
            })
            .await?;
        let gate = match gate {
            Ok(gate) => gate,
            Err(error) if legacy_fixture => return Response::error(sanitize(&error.detail), 400),
            Err(error) => return observed_failure_response(
                &project, operation.as_deref(), 400, error.classified(), error.admission_observation,
                error.native_refusal_reason,
            ),
        };
        if gate.hide {
            return Response::error("crash_injected:after_store", 500);
        }
        if inspection {
            return Response::from_json(&gate.response);
        }
        if let Some(pull) = gate.pull {
            if pull.purpose == "sync" {
                return self.sync_pulled(storage_key, &project, pull).await;
            }
            let events = self.fetch_all(&pull).await;
            if pull.purpose == "establish" {
                return self.establish_pulled(storage_key, &project, pull, events, legacy_fixture).await;
            }
            return Response::error("pull purpose is not recognized", 400);
        }
        let mut response = gate.response;
        if let (true, Some(revision)) = (readiness, option_env!("WATCHDOG_MARMOT_READER_REVISION")) {
            response["readerBuildRevision"] = json!(revision);
        }
        if let Some(count) = response.as_object_mut()
            .and_then(|body| body.remove("skippedNotificationOutputs"))
            .and_then(|count| count.as_u64())
            .filter(|count| *count > 0)
        {
            console_log!("{}", json!({
                "event": "marmot_notification_output_skipped", "projectId": project,
                "operationId": operation, "reason": "invalid_notification_gossip", "count": count,
            }));
        }
        if response.get("welcomes").and_then(|value| value.as_array()).is_some()
            && response.get("publicationRelays").and_then(|value| value.as_array()).is_some_and(|items| !items.is_empty())
        {
            self.publish_welcomes(storage_key, &project, &mut response).await?;
        }
        if let Some(publish) = gate.publish {
            self.publish_prepared(storage_key, &project, publish, &mut response).await?;
        }
        if gate.follow_push && response["messagePhase"] == "relay_accepted" {
            if let Some(operation_id) = response["operationId"].as_str().map(str::to_string) {
                self.publish_push(storage_key, &project, &operation_id, &mut response).await?;
            }
        }
        self.respond(storage_key, &project, response).await
    }

    async fn discover_roster_packages(
        &self, project: &str, key: [u8; 32], command: &mut Command,
    ) -> std::result::Result<(), String> {
        let operation = command.operation_id.as_deref().or(command.operation_id_camel.as_deref())
            .ok_or("operationId is required")?.to_owned();
        let roster = command.roster.clone();
        let sender = command.sender_pubkey.clone();
        let project = project.to_owned();
        let sql = self.sql.clone();
        let allow_loopback = self.allow_loopback;
        let plan = self.state.block_concurrency_while(async move {
            let plan = async {
                let row = load(&sql)?.ok_or("account is not initialized")?;
                if sender.as_ref().is_some_and(|sender| sender != &row.account_hex) {
                    return Err("sender identity mismatch".into());
                }
                #[cfg(mdk_selected_queries)]
                if granular::retained_runtime(&row, allow_loopback) {
                    let mut scope = granular::ScopedAccount::open_operational(&sql, key, &project, &row, allow_loopback)?
                        .ok_or("scoped roster is unavailable")?;
                    let (recipients, relays) = scope.retained_roster_targets(&operation, &roster).await?;
                    relay::validate_relays(&relays, allow_loopback)?;
                    return Ok((recipients, relays));
                }
                let session = match granular::ScopedAccount::open(&sql, key, &project, &row)? {
                    Some(mut scope) => scope.protocol()?,
                    None => open_committed(&sql, key, &project, &row)?,
                };
                let recipients = session.roster_package_recipients(&operation, &roster)
                    .map_err(|error| error.to_string())?;
                let relays = session.binding().map_err(|error| error.to_string())?.relays;
                relay::validate_relays(&relays, allow_loopback)?;
                Ok::<_, String>((recipients, relays))
            }.await;
            Ok(plan)
        }).await.map_err(|error| error.to_string())??;
        let (recipients, relays) = plan;
        for recipient in &recipients {
            let filter = json!({"kinds":[5, 30443], "authors":[recipient], "limit":20});
            let events = relay::fetch_events(&relays, filter, self.allow_loopback).await
                .map_err(|error| error.to_string())?;
            // The canonical roster currently admits one qualified package per account.
            let package = Session::recipient_key_packages(&events, recipient).into_iter().next()
                .ok_or("recipient key package was not found")?;
            command.members.push(MemberPackage {
                bytes_hex: hex::encode(package.bytes),
                protocol_profile: Some("current".into()),
                event_id_hex: package.source.map(|source| hex::encode(source.event_id.as_slice())),
            });
        }
        command.relays = relays;
        command.publish = true;
        Ok(())
    }

    /// Overlays the stored projection on the response and serializes it.
    async fn respond(&self, storage_key: [u8; 32], project: &str, response: Value) -> Result<Response> {
        apply_projection(
            &self.state,
            &self.sql,
            storage_key,
            project,
            self.allow_loopback,
            response,
        )
        .await
    }

    /// Reads every filter of a pull. A relay set that cannot be read
    /// contributes nothing.
    async fn fetch_all(&self, pull: &Pull) -> Vec<Value> {
        let mut events = Vec::new();
        for filter in &pull.filters {
            if let Ok(found) = relay::fetch_events(&pull.relays, filter.clone(), self.allow_loopback).await {
                events.extend(found);
            }
        }
        events
    }

    /// Reads each sync stream and ingests its page in a gated step.
    async fn sync_pulled(&self, storage_key: [u8; 32], project: &str, pull: Pull) -> Result<Response> {
        let fail_after_ingress = self.allow_loopback && pull.fault.as_deref() == Some(TEST_SYNC_AFTER_INGRESS);
        let mut pages = Vec::new();
        let mut chats = Vec::new();
        for (filter, plan) in pull.filters.iter().zip(pull.sync_pages.iter()) {
            let verified_filter = serde_json::from_value(filter.clone())
                .map_err(|_| Error::RustError("invalid synchronization filter".into()))?;
            let found = relay::fetch_sync_pages(&pull.relays, filter, &verified_filter, self.allow_loopback)
                .await.map_err(Error::RustError)?;
            let plan = plan.clone();
            let stream = plan.stream.clone();
            let sql = self.sql.clone();
            let project_for_sync = project.to_owned();
            let ingested = self
                .state
                .block_concurrency_while(async move {
                    Ok(ingest_pulled(
                        &sql,
                        storage_key,
                        &project_for_sync,
                        found,
                        &plan,
                        &verified_filter,
                        fail_after_ingress,
                    )
                    .await)
                })
                .await?;
            let ingested = match ingested {
                Ok(result) => result,
                Err(error) => json!({"stream":stream,"ingested":0,"chats":[],
                    "failed":true,"error":sanitize(&error)}),
            };
            if let Some(found) = ingested.get("chats").and_then(|value| value.as_array()) {
                chats.extend(found.clone());
            }
            pages.push(ingested);
        }
        Response::from_json(&json!({
            "ok": !pages.is_empty() && pages.iter().all(|page| page["failed"] != true),
            "projectId": project,
            "pages": pages,
            "chats": chats
        }))
    }

    /// Creates the conversation from the pulled key packages, then publishes
    /// its welcomes.
    async fn establish_pulled(&self, storage_key: [u8; 32], project: &str, pull: Pull, events: Vec<Value>, legacy_fixture: bool) -> Result<Response> {
        let relays = pull.relays.clone();
        let operation_id = pull.operation_id.clone();
        let sql = self.sql.clone();
        let project_for_group = project.to_owned();
        let conversation = pull.conversation;
        let migration_source = pull.migration_source;
        let allow_loopback = self.allow_loopback;
        let created = self
            .state
            .block_concurrency_while(async move {
                Ok(establish_from(
                    &sql,
                    storage_key,
                    &project_for_group,
                    &operation_id,
                    relays,
                    events,
                    &conversation,
                    migration_source.as_deref(),
                    allow_loopback,
                )
                .await)
            })
            .await?;
        let mut response = match created {
            Ok(response) => response,
            Err(error) if error == granular::ELECTIVE_CAPACITY => {
                if legacy_fixture {
                    return Response::error(&error, 400);
                }
                let failure = GateFailure::at(Stage::PersistAdmission)(error).classified();
                return failure_response(project, Some(&pull.operation_id), 400, failure);
            }
            Err(error) => return Err(Error::RustError(sanitize(&error))),
        };
        if pull.fault.as_deref() == Some("before_welcome_publish") {
            return self.respond(storage_key, project, response).await;
        }
        self.publish_welcomes(storage_key, project, &mut response).await?;
        self.respond(storage_key, project, response).await
    }

    /// Publishes each welcome in the response to its publication relays and
    /// writes the resulting message phase back into the response.
    async fn publish_welcomes(&self, storage_key: [u8; 32], project: &str, response: &mut Value) -> Result<()> {
        let relays = response
            .get("publicationRelays")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let Some(welcomes) = response.get("welcomes").and_then(|value| value.as_array()).cloned() else {
            return Ok(());
        };
        for welcome in welcomes {
            let message: TransportMessage = serde_json::from_value(welcome)
                .map_err(|error| Error::RustError(error.to_string()))?;
            let event = Session::transport_json(&message)
                .map_err(|error| Error::RustError(error.to_string()))?;
            let operation_id = response["publicationOperationId"].as_str()
                .or_else(|| response["operationId"].as_str()).unwrap_or_default().to_string();
            let phase = publish_and_record(
                &self.state,
                &self.sql,
                storage_key,
                project,
                &operation_id,
                "message",
                &relays,
                &event,
                self.allow_loopback,
            )
            .await?;
            response["messagePhase"] = json!(phase);
            response["messageState"] = json!(phase);
        }
        Ok(())
    }

    /// Publishes the message or push the command prepared.
    async fn publish_prepared(&self, storage_key: [u8; 32], project: &str, publish: Publish, response: &mut Value) -> Result<()> {
        let kind = match publish.kind {
            PublishKind::Message => "message",
            PublishKind::Push => "push",
        };
        let phase = publish_and_record(
            &self.state,
            &self.sql,
            storage_key,
            project,
            &publish.operation_id,
            kind,
            &publish.relays,
            &publish.event,
            self.allow_loopback,
        )
        .await?;
        if kind == "message" {
            response["messagePhase"] = json!(phase);
            response["messageState"] = json!(phase);
        } else {
            response["pushPhase"] = json!(phase);
            response["pushState"] = json!(phase);
        }
        Ok(())
    }

    /// Builds the push work for an operation in a gated step.
    async fn gated_prepare_push(&self, storage_key: [u8; 32], project: &str, operation_id: &str, rediscovery: bool) -> Result<PushWork> {
        let sql = self.sql.clone();
        let allow_loopback = self.allow_loopback;
        let project_for_push = project.to_owned();
        let operation_for_push = operation_id.to_owned();
        self.state
            .block_concurrency_while(async move {
                Ok(prepare_push(
                    &sql,
                    storage_key,
                    &project_for_push,
                    &operation_for_push,
                    allow_loopback,
                    rediscovery,
                )
                .await)
            })
            .await?
            .map_err(|error| Error::RustError(sanitize(&error)))
    }

    /// Reads the inbox relay lists of push servers that have none stored and
    /// admits them in a gated step.
    async fn discover_inboxes(&self, storage_key: [u8; 32], project: &str, work: &PushWork) -> Result<()> {
        let allow_loopback = self.allow_loopback;
        let mut found = Vec::new();
        for server in &work.discover {
            let filter = json!({"kinds": [10050], "authors": [server], "limit": 8});
            if let Ok(events) = relay::fetch_events(&work.discovery_relays, filter, allow_loopback).await {
                found.extend(events);
            }
        }
        let sql = self.sql.clone();
        let project_for_inbox = project.to_owned();
        let servers = work.discover.clone();
        let admitted = self
            .state
            .block_concurrency_while(async move {
                Ok(admit_inboxes(&sql, storage_key, &project_for_inbox, &servers, found, allow_loopback).await)
            })
            .await?;
        admitted.map_err(|error| Error::RustError(sanitize(&error)))
    }

    /// Sends the push triggers that follow an accepted message, discovering
    /// push-server inboxes first when none are stored.
    async fn publish_push(&self, storage_key: [u8; 32], project: &str, operation_id: &str, response: &mut Value) -> Result<()> {
        let mut prepared = self.gated_prepare_push(storage_key, project, operation_id, false).await?;
        if !prepared.discover.is_empty() && !prepared.discovery_relays.is_empty() {
            self.discover_inboxes(storage_key, project, &prepared).await?;
            prepared = self.gated_prepare_push(storage_key, project, operation_id, true).await?;
        }
        let jobs = prepared.jobs;
        if jobs.is_empty() {
            if let Some(phase) = prepared.phase {
                response["pushPhase"] = json!(phase);
                response["pushState"] = json!(phase);
            }
        }
        for (event, relays) in jobs {
            let operation_id = response["operationId"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let phase = publish_and_record(
                &self.state,
                &self.sql,
                storage_key,
                project,
                &operation_id,
                "push",
                &relays,
                &event,
                self.allow_loopback,
            )
            .await?;
            response["pushPhase"] = json!(phase);
            response["pushState"] = json!(phase);
            if let Some(event_id) = event.get("id").and_then(|item| item.as_str()) {
                if response["pushEventId"].is_null() {
                    response["pushEventId"] = json!(event_id);
                }
            }
        }
        Ok(())
    }
}
