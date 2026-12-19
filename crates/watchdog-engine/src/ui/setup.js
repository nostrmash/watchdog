(() => {
  "use strict";
  const {
    TOKEN_KEY,
    view,
    app,
    el,
    replace,
    checkTypes,
    typePicker,
    explain,
    explainNode,
    brand,
    storedTheme,
    applyTheme,
  } = document.watchdogUi;

  const state = { token: "" };

  function storedToken() {
    try {
      return sessionStorage.getItem(TOKEN_KEY) || "";
    } catch {
      return "";
    }
  }

  function storeToken(token) {
    try {
      if (token) sessionStorage.setItem(TOKEN_KEY, token);
      else sessionStorage.removeItem(TOKEN_KEY);
    } catch {
      /* Storage is unavailable. The token then lasts until the page reloads. */
    }
  }

  async function api(path, options) {
    const request = options || {};
    const headers = { authorization: "Bearer " + state.token };
    let body;
    if (request.body !== undefined) {
      headers["content-type"] = "application/json";
      body = JSON.stringify(request.body);
    }
    const response = await fetch(path, {
      method: request.method || "GET",
      headers,
      body,
      cache: "no-store",
      credentials: "omit",
    });
    /* A refusal from a runtime may be plain text. Its status says enough. */
    const data = await response.json().catch(() => null);
    return { status: response.status, ok: response.ok, data: data || {} };
  }

  const SETUP_KEY = "watchdog.setup";
  const SETUP_STEPS = [
    ["project", "Project"],
    ["target", "Target"],
    ["check", "Check"],
    ["sender", "Sender"],
    ["recipient", "Recipient"],
    ["conversation", "Conversation"],
    ["acceptance", "Acceptance"],
    ["test", "Test alert"],
    ["enable", "Monitoring"],
  ];

  function readProgress() {
    try {
      const raw = sessionStorage.getItem(SETUP_KEY);
      const parsed = raw ? JSON.parse(raw) : {};
      return parsed && typeof parsed === "object" ? parsed : {};
    } catch {
      return {};
    }
  }

  function writeProgress(progress) {
    try {
      sessionStorage.setItem(SETUP_KEY, JSON.stringify(progress));
    } catch {
      /* The server catalog remains the record if this tab cannot store one. */
    }
  }

  function startSetup() {
    const remembered = readProgress();
    const requested = new URLSearchParams(location.search).get("project") || "";
    const box = {
      token: storedToken(),
      revision: null,
      note: "",
      noteKind: "",
      status: null,
      step: "project",
      projectId: requested || remembered.projectId || "",
      fields: {},
      fieldErrors: {},
      runtime: "",
      alertId: "",
      polling: 0,
      override: false,
      busy: false,
      focusStep: false,
    };
    function remember(extra) {
      const saved = readProgress();
      writeProgress(
        Object.assign({}, saved, { projectId: box.projectId, revision: box.revision }, extra || {}),
      );
    }
    function field(key, label, type, extra) {
      const id = "setup-" + key;
      const problem = box.fieldErrors[key] || "";
      return el(
        "label",
        { class: "field", for: id },
        label,
        el(
          "input",
          Object.assign(
            {
              id: id,
              "data-key": key,
              type: type || "text",
              autocomplete: "off",
              spellcheck: "false",
              value: box.fields[key] || "",
              "aria-invalid": problem ? "true" : "false",
              "aria-describedby": problem ? id + "-error" : "",
              oninput: (event) => {
                box.fields[key] = event.target.value;
                const previous = box.fieldErrors[key] || "";
                const next = fieldProblem(key);
                if (next) box.fieldErrors[key] = next;
                else delete box.fieldErrors[key];
                if (key !== "nsec" && key !== "token" && key !== "secret") {
                  const saved = readProgress();
                  const draft = Object.assign({}, saved.draft || {});
                  draft[key] = event.target.value;
                  writeProgress(
                    Object.assign({}, saved, {
                      projectId: box.projectId,
                      revision: box.revision,
                      draft: draft,
                    }),
                  );
                }
                if (next !== previous) draw();
              },
            },
            extra || {},
          ),
        ),
        problem
          ? el("span", { id: id + "-error", class: "small", role: "alert", text: problem })
          : null,
      );
    }
    function fieldProblem(key) {
      const text = value(key);
      if (!text) return "";
      if (key === "project" && !/^[a-z][a-z0-9-]{0,63}$/.test(text)) {
        return "A project id starts with a letter and then uses lowercase letters, digits and hyphens.";
      }
      if (key === "monitor" && !/^[a-z][a-z0-9-]{0,63}$/.test(text)) {
        return "A monitor id starts with a letter and then uses lowercase letters, digits and hyphens.";
      }
      if (key === "url" && text.indexOf("https:" + "//") !== 0) {
        return "The address has to use HTTPS.";
      }
      if (key === "interval") {
        const parsed = Number(text);
        if (!Number.isFinite(parsed) || parsed < 60 || parsed > 86400) {
          return "The interval is 60 to 86400 seconds.";
        }
      }
      if (key === "failure" || key === "recovery") {
        const parsed = Number(text);
        if (!Number.isFinite(parsed) || parsed < 1 || parsed > 10) {
          return "Enter a whole number from 1 to 10.";
        }
      }
      return "";
    }
    function value(key) {
      return (box.fields[key] || "").trim();
    }
    function integer(key, fallback) {
      const parsed = Number(value(key));
      return Number.isFinite(parsed) ? Math.trunc(parsed) : fallback;
    }
    function rank(name) {
      return SETUP_STEPS.findIndex((item) => item[0] === name);
    }
    function furthest(status) {
      if (!status || status.project !== true) return "project";
      if (status.target !== true) return "target";
      if (status.thresholdsSet !== true) return "check";
      if (status.sender !== true) return "sender";
      if (status.recipient !== true) return "recipient";
      if (status.join === "invitation_cancelled") return "acceptance";
      if (status.conversationAuthority !== "established") return "conversation";
      if (status.join !== "joined" || status.recipientTokenReady !== true) return "acceptance";
      const test = status.test || {};
      if (test.relay !== "accepted" || test.push !== "accepted") return "test";
      return "enable";
    }
    function fillFields(status) {
      const saved = readProgress();
      const draft = saved.revision === box.revision && saved.draft ? saved.draft : {};
      const pick = (key, server) =>
        draft[key] !== undefined && String(draft[key]) !== "" ? String(draft[key]) : server || "";
      box.fields.project = box.projectId || "";
      box.fields.name = pick("name", status && status.projectName);
      box.fields.monitor = pick("monitor", status && status.monitorId);
      box.fields.monitorName = pick("monitorName", status && status.monitorName);
      box.fields.url = pick("url", status && status.url);
      box.fields.monitorKind = pick("monitorKind", "http");
      box.fields.address = pick("address", "");
      box.fields.interval = pick("interval", String((status && status.intervalSeconds) || 60));
      box.fields.failure = pick("failure", String((status && status.failureThreshold) || 2));
      box.fields.recovery = pick("recovery", String((status && status.recoveryThreshold) || 2));
      box.fields.recipient = pick("recipient", status && status.recipientKey);
      box.fields.groupName = pick("groupName", status && status.groupName);
      box.fields.conversation = pick("conversation", (status && status.conversation) || "direct");
      if (box.fields.conversation !== "group") box.fields.conversation = "direct";
    }
    async function loadStatus(discardDraft) {
      state.token = box.token;
      if (!box.projectId) {
        box.status = null;
        try {
          const catalog = await api("/v1/operator/catalog");
          if (catalog.ok && typeof catalog.data.revision === "number") {
            box.revision = catalog.data.revision;
          }
        } catch {
          /* The first save reports that the server could not be reached. */
        }
        return;
      }
      let catalog;
      let status;
      try {
        catalog = await api("/v1/operator/catalog");
        status = await api("/v1/operator/onboarding?project=" + encodeURIComponent(box.projectId));
      } catch {
        box.note = "The server could not be reached. Nothing was changed.";
        box.noteKind = "warn";
        return;
      }
      if (catalog.ok && typeof catalog.data.revision === "number") {
        box.revision = catalog.data.revision;
      }
      if (!status.ok) {
        box.note = (status.data && status.data.error) || "The project could not be read.";
        box.noteKind = "bad";
        return;
      }
      if (discardDraft) {
        const saved = readProgress();
        writeProgress({
          projectId: box.projectId,
          revision: box.revision,
          alertId: saved.alertId || "",
          alertSender: saved.alertSender || "",
          alertRecipient: saved.alertRecipient || "",
        });
      }
      box.status = status.data;
      fillFields(status.data);
      const saved = readProgress();
      if (
        !status.data.testAlertId &&
        saved.alertId &&
        saved.alertSender === status.data.senderCredential &&
        saved.alertRecipient === status.data.recipientKey
      ) {
        const bound = await call(
          "/v1/operator/setup/test",
          { project: box.projectId, alertId: saved.alertId },
          true,
        );
        if (bound.ok) {
          const again = await api(
            "/v1/operator/onboarding?project=" + encodeURIComponent(box.projectId),
          );
          if (again.ok) {
            box.status = again.data;
            if (typeof again.data.revision === "number") box.revision = again.data.revision;
          }
        }
      }
    }
    async function call(path, body, quiet) {
      state.token = box.token;
      let result;
      try {
        result = await api(path, {
          method: "POST",
          body: Object.assign({ expectedRevision: box.revision }, body),
        });
      } catch {
        box.note = "The server could not be reached. Nothing was changed.";
        box.noteKind = "warn";
        return { ok: false, status: 0, data: {} };
      }
      if (result.status === 409) {
        if (!quiet) {
          box.note =
            "The catalog changed in another session. This page is showing that revision. The edit was not applied.";
          box.noteKind = "warn";
          await loadStatus(true);
        }
        return result;
      }
      if (!result.ok) {
        box.note = (result.data && result.data.error) || "The change was rejected.";
        box.noteKind = "bad";
      } else if (!quiet) {
        box.note = "";
        box.noteKind = "";
      }
      if (result.data && typeof result.data.revision === "number") {
        box.revision = result.data.revision;
      }
      return result;
    }
    async function advance(result) {
      if (!result.ok) return draw();
      box.fields.secret = "";
      await loadStatus(true);
      box.step = furthest(box.status);
      box.focusStep = true;
      draw();
    }
    function phaseWord(value, overall) {
      if (
        value === "relay_accepted" ||
        value === "push_trigger_accepted" ||
        value === "accepted" ||
        value === "message_accepted" ||
        value === "published"
      ) {
        return "accepted";
      }
      // A relay-accepted message whose push trigger settled as unobservable
      // is accepted. The server uses the same rule for the onboarding words.
      if (
        (value === "unobservable" || value === "push_unobservable") &&
        overall === "relay_accepted"
      ) {
        return "accepted";
      }
      if (
        overall === "failed" ||
        value === "failed" ||
        value === "rejected" ||
        value === "terminal_failure"
      ) {
        return "failed";
      }
      if (value || overall === "queued" || overall === "retrying" || overall === "relay_accepted") {
        return "waiting";
      }
      return "not sent";
    }
    function pushWord(message, push, overall) {
      const messageReady =
        message === "relay_accepted" ||
        message === "push_trigger_accepted" ||
        message === "accepted" ||
        message === "message_accepted" ||
        message === "published";
      if (messageReady && (push === "unobservable" || push === "push_unobservable")) {
        return "accepted";
      }
      return phaseWord(push, overall);
    }
    function shownPhase(word) {
      if (word === "not_sent" || !word) return "not sent";
      return word;
    }
    function deliveryLines() {
      const test = (box.status && box.status.test) || {};
      // The onboarding payload is the acceptance record. A raw outbox row
      // still says "unobservable" after that push has settled.
      if (test.relay || test.push) {
        return { relay: shownPhase(test.relay), push: shownPhase(test.push) };
      }
      const row = box.delivery || {};
      return {
        relay: phaseWord(row.messageState, row.state),
        push: pushWord(row.messageState, row.pushState, row.state),
      };
    }
    function stopPoll() {
      if (!box.polling) return;
      clearInterval(box.polling);
      box.polling = 0;
    }
    async function refreshDelivery() {
      const id = (box.status && box.status.testAlertId) || box.alertId;
      if (!id) return;
      try {
        const row = await api("/v1/outbox/" + encodeURIComponent(id));
        if (row.ok) box.delivery = row.data;
        const status = await api(
          "/v1/operator/onboarding?project=" + encodeURIComponent(box.projectId),
        );
        if (status.ok) box.status = status.data;
      } catch {
        box.note = "The server could not be reached. The test alert was not sent again.";
        box.noteKind = "warn";
      }
      const next = furthest(box.status);
      if (box.step === "test" && rank(next) > rank(box.step)) {
        box.step = next;
        box.focusStep = true;
      }
      draw();
    }
    function armPoll() {
      if (box.polling) return;
      box.polling = setInterval(() => {
        if (box.step !== "test") {
          stopPoll();
          return;
        }
        refreshDelivery();
      }, 3000);
    }
    function monitorBody(thresholdsSet) {
      const status = box.status || {};
      return {
        id: value("monitor") || status.monitorId,
        project: box.projectId,
        name: value("monitorName") || status.monitorName,
        url: value("url") || status.url,
        kind: value("monitorKind") || "http",
        address: value("address"),
        recordType: value("recordType") || "A",
        expected: value("expected"),
        predicate: value("predicate"),
        predicateEquals: value("predicateEquals"),
        bodyContains: value("bodyContains"),
        expectedStatus: integer("expectedStatus", 200),
        maxLatencyMs: integer("maxLatencyMs", 0),
        warnDays: integer("warnDays", 14),
        sha256: value("sha256"),
        secret: value("secret"),
        routingProfile: value("routingProfile"),
        hubName: value("hubName"),
        hubRegion: value("hubRegion"),
        severity: value("severity") || "critical",
        public: box.fields.public === "yes",
        intervalSeconds: thresholdsSet ? integer("interval", 60) : status.intervalSeconds || 60,
        failureThreshold: thresholdsSet ? integer("failure", 2) : status.failureThreshold || 2,
        recoveryThreshold: thresholdsSet ? integer("recovery", 2) : status.recoveryThreshold || 2,
        thresholdsSet: thresholdsSet,
      };
    }
    async function tryCheck() {
      if (box.busy) return;
      box.busy = true;
      const body = monitorBody(true);
      const result = await call("/v1/operator/monitors/try", body, true);
      box.busy = false;
      box.fields.secret = "";
      if (!result.ok) {
        box.note = (result.data && result.data.error) || "The check was not tried.";
        box.noteKind = "bad";
      } else {
        box.note =
          "This check was tried once and was not saved. Result: " +
          ((result.data && result.data.status) || "unknown") +
          ". " +
          ((result.data && result.data.summary) || "");
        box.noteKind = result.data && result.data.status === "healthy" ? "ok" : "warn";
      }
      draw();
    }
    async function saveProject() {
      if (box.busy) return;
      box.fieldErrors = {};
      if (!/^[a-z][a-z0-9-]{0,63}$/.test(value("project"))) {
        box.fieldErrors.project =
          "A project id starts with a letter and then uses lowercase letters, digits and hyphens.";
      }
      if (!value("name")) box.fieldErrors.name = "Enter a project name.";
      if (box.fieldErrors.project || box.fieldErrors.name) {
        box.note = "Fix the marked fields. Nothing was saved.";
        box.noteKind = "bad";
        draw();
        return;
      }
      box.busy = true;
      box.projectId = value("project");
      const result = await call("/v1/operator/projects", {
        id: box.projectId,
        name: value("name"),
      });
      box.busy = false;
      await advance(result);
    }
    async function saveTarget() {
      if (box.busy) return;
      box.fieldErrors = {};
      const kind = value("monitorKind") || "http";
      const needsUrl =
        kind === "http" ||
        kind === "http_json" ||
        kind === "nostr_relay" ||
        kind === "blossom" ||
        kind === "lightning" ||
        kind === "esplora" ||
        kind === "alby_hub" ||
        kind === "btcpay";
      if (needsUrl && value("url").indexOf("https:" + "//") !== 0) {
        box.fieldErrors.url = "The address has to use HTTPS.";
      }
      if (!value("monitor") || !value("monitorName")) {
        box.fieldErrors.monitor = "Enter a monitor id and a name.";
      } else if (fieldProblem("monitor")) {
        box.fieldErrors.monitor = fieldProblem("monitor");
      }
      if (box.fieldErrors.url || box.fieldErrors.monitor) {
        box.note = "Fix the marked fields. Nothing was saved.";
        box.noteKind = "bad";
        draw();
        return;
      }
      box.busy = true;
      const path =
        box.status && box.status.target ? "/v1/operator/monitors/edit" : "/v1/operator/monitors";
      const result = await call(path, monitorBody(false));
      box.busy = false;
      await advance(result);
    }
    async function saveCheck() {
      if (box.busy) return;
      box.busy = true;
      const path =
        box.status && box.status.target ? "/v1/operator/monitors/edit" : "/v1/operator/monitors";
      const result = await call(path, monitorBody(true));
      box.busy = false;
      await advance(result);
    }
    async function generateSender() {
      if (box.senderRunning) return;
      box.senderRunning = true;
      box.busy = true;
      draw();
      let queued;
      try {
        const result = await call("/v1/operator/credentials/generate", {
          project: box.projectId,
          purpose: "nostr_sender",
          attach: true,
          operationId: "setup:" + box.projectId + ":sender",
        });
        if (result.ok && result.data && result.data.reused === true) {
          box.note = "The existing sender was kept.";
          box.noteKind = "";
        } else if (result.ok) {
          box.note = "A dedicated sender is ready. Its private key stays on this server.";
          box.noteKind = "";
        }
        if (result.ok) {
          await loadStatus(false);
          box.step = furthest(box.status);
          box.focusStep = true;
        }
      } finally {
        box.senderRunning = false;
        box.busy = false;
        queued = box.queuedRecipient === true;
        box.queuedRecipient = false;
        draw();
      }
      if (queued) await saveRecipient();
    }
    async function importSender() {
      if (box.busy) return;
      box.busy = true;
      const secret = value("nsec");
      box.fields.nsec = "";
      const result = await call("/v1/operator/credentials/import", {
        project: box.projectId,
        purpose: "nostr_sender",
        sender: secret,
        attach: true,
      });
      box.busy = false;
      if (result.ok) {
        box.note =
          "The dedicated sender was imported. The private key is not shown again. A previous test no longer counts.";
        box.noteKind = "";
        await loadStatus(true);
        box.step = furthest(box.status);
        box.focusStep = true;
      }
      draw();
    }
    async function saveRoute() {
      const conversation = box.fields.conversation === "group" ? "group" : "direct";
      return call("/v1/operator/routes", {
        project: box.projectId,
        recipient: value("recipient"),
        conversation: conversation,
        groupName: conversation === "group" ? value("groupName") : "",
      });
    }
    async function saveRecipient() {
      if (box.busy || box.senderRunning) {
        box.queuedRecipient = true;
        return;
      }
      box.busy = true;
      draw();
      const result = await saveRoute();
      box.busy = false;
      await advance(result);
    }
    async function establish() {
      if (box.busy) return;
      if (box.status && box.status.join === "invitation_cancelled") {
        box.note =
          "The invitation was cancelled. Setup does not open another conversation. Ordinary alerts stay paused.";
        box.noteKind = "warn";
        draw();
        return;
      }
      box.busy = true;
      const saved = await saveRoute();
      if (!saved.ok) {
        box.busy = false;
        draw();
        return;
      }
      await loadStatus(true);
      const mode = box.status && box.status.conversation === "group" ? "group" : "direct";
      let opened;
      try {
        opened = await api("/v1/diagnostics/marmot/onboard", {
          method: "POST",
          body: {
            projectId: box.projectId,
            operationId:
              mode === "group" ? "initial:" + box.projectId + ":group" : "initial:" + box.projectId,
            replace: false,
          },
        });
      } catch {
        box.busy = false;
        box.note = "The server could not be reached. The conversation was not opened.";
        box.noteKind = "warn";
        draw();
        return;
      }
      await loadStatus(false);
      box.busy = false;
      const authority = box.status && box.status.conversationAuthority;
      if (!opened.ok || (opened.data && opened.data.connected === false)) {
        box.note =
          mode === "group"
            ? "The authority did not establish the group. A group saved only here is not ready. Ordinary alerts stay paused."
            : "The authority did not establish the conversation. Ordinary alerts stay paused.";
        box.noteKind = "warn";
      } else if (authority === "local_only") {
        box.note =
          "A group is saved only on this server. The authority has not established it. Ordinary alerts stay paused.";
        box.noteKind = "warn";
      } else if (authority === "established") {
        box.note =
          "The conversation is established on the authority. Ask the recipient to accept it in WhiteNoise.";
        box.noteKind = "";
      } else if (authority === "cancelled") {
        box.note =
          "The invitation was cancelled. Setup does not open another conversation. Ordinary alerts stay paused.";
        box.noteKind = "warn";
      } else {
        box.note =
          "The authority was asked. It has not confirmed the conversation yet. Ordinary alerts stay paused.";
        box.noteKind = "warn";
      }
      box.step = furthest(box.status);
      box.focusStep = true;
      draw();
    }
    async function sendTest() {
      if (box.busy) return;
      box.busy = true;
      let result;
      try {
        result = await api("/v1/diagnostics/test-alert", {
          method: "POST",
          body: { projectId: box.projectId, transport: "marmot" },
        });
      } catch {
        box.busy = false;
        box.note = "The server could not be reached. The test alert was not sent.";
        box.noteKind = "warn";
        draw();
        return;
      }
      box.busy = false;
      if (result.status !== 202) {
        box.note =
          result.status === 429
            ? "Not sent. A project may send three test alerts an hour, and this one has used them."
            : "The test alert was refused: " +
              ((result.data && result.data.error) || "HTTP " + result.status) +
              ".";
        box.noteKind = "bad";
        draw();
        return;
      }
      box.alertId = (result.data && result.data.alertId) || "";
      remember({
        alertId: box.alertId,
        alertSender: box.status && box.status.senderCredential,
        alertRecipient: box.status && box.status.recipientKey,
        draft: {},
      });
      const bound = await call("/v1/operator/setup/test", {
        project: box.projectId,
        alertId: box.alertId,
      });
      if (bound.ok) {
        box.note =
          "The test alert was sent because you asked. Relay acceptance and push-trigger acceptance are below. Physical phone delivery is separate and was not observed.";
        box.noteKind = "";
      }
      await refreshDelivery();
      armPoll();
    }
    async function enableMonitoring(override) {
      if (box.busy) return;
      if (box.status && box.status.monitoring === "enabled") {
        location.assign("/dashboard");
        return;
      }
      if (override && !box.override) {
        box.note = "Check the warning before enabling monitoring without an accepted test.";
        box.noteKind = "warn";
        draw();
        return;
      }
      box.busy = true;
      const body = { id: box.status && box.status.monitorId };
      if (override) body.overrideAcknowledgement = "enable-without-accepted-test";
      const result = await call("/v1/operator/monitors/resume", body);
      box.busy = false;
      if (!result.ok) {
        if (!box.note) {
          box.note = (result.data && result.data.error) || "Monitoring stayed paused.";
          box.noteKind = "warn";
        }
        draw();
        return;
      }
      location.assign("/dashboard");
    }
    function acceptanceCopy(status) {
      if (!status) return "Readiness could not be summarized.";
      if (status.join === "invitation_cancelled") {
        return "The invitation was cancelled. Setup does not open another conversation. Ordinary alerts stay paused.";
      }
      if (status.join === "joined" && status.recipientTokenReady === true) {
        return "The recipient has joined and a push token is ready.";
      }
      if (status.join === "tokens_missing") {
        return "The recipient has joined, and no push token is ready. Ordinary alerts stay paused.";
      }
      if (status.join === "invited") {
        return "An invitation was sent. Ask the recipient to accept it in WhiteNoise. Ordinary alerts stay paused.";
      }
      if (status.conversationAuthority === "not_observed") {
        return "The conversation authority could not be read. This is not treated as joined or as not joined.";
      }
      return "The authority has not seen the recipient join. Ordinary alerts stay paused.";
    }
    function stageOf(step) {
      if (step === "project" || step === "target" || step === "check") return "service";
      if (
        step === "sender" ||
        step === "recipient" ||
        step === "conversation" ||
        step === "acceptance"
      )
        return "alerts";
      if (step === "test") return "test";
      return "enable";
    }
    function typeFields() {
      const kind = box.fields.monitorKind || "http";
      const fields = [];
      if (
        kind === "http" ||
        kind === "http_json" ||
        kind === "nostr_relay" ||
        kind === "blossom" ||
        kind === "lightning" ||
        kind === "esplora" ||
        kind === "alby_hub" ||
        kind === "btcpay"
      ) {
        fields.push(field("url", "HTTPS URL", "url"));
      }
      if (kind === "tcp" || kind === "dns" || kind === "tls_expiry" || kind === "electrum") {
        fields.push(field("address", kind === "dns" ? "DNS name" : "Host and port"));
      }
      if (kind === "http_json") {
        fields.push(field("predicate", "JSON field, starting with /"));
        fields.push(field("predicateEquals", "Expected value"));
      }
      if (kind === "http") {
        fields.push(field("bodyContains", "Text the body must contain"));
        fields.push(field("expectedStatus", "Expected status", "number"));
        fields.push(field("maxLatencyMs", "Latency limit in milliseconds", "number"));
      }
      if (kind === "dns") {
        fields.push(field("recordType", "Record type"));
        fields.push(field("expected", "Expected answer"));
      }
      if (kind === "tls_expiry")
        fields.push(field("warnDays", "Warn this many days before expiry", "number"));
      if (kind === "blossom") fields.push(field("sha256", "Expected SHA-256 digest"));
      if (kind === "lightning" || kind === "alby_hub" || kind === "btcpay" || kind === "http") {
        fields.push(
          field(
            "secret",
            kind === "lightning" ? "Read-only macaroon" : "API key or token",
            "password",
          ),
        );
      }
      if (kind === "alby_hub") {
        fields.push(field("routingProfile", "Routing profile"));
        fields.push(field("hubName", "Hub name"));
        fields.push(field("hubRegion", "Hub region"));
      }
      return fields;
    }
    function stepPanel() {
      const status = box.status;
      const stage = stageOf(box.step);
      if (stage === "service") {
        const cloudflare =
          box.runtime === "cloudflare" || (status && status.dnsPinning === "unavailable");
        const types = checkTypes(cloudflare);
        let kind = box.fields.monitorKind || "http";
        if (!types.some((item) => item[0] === kind)) {
          kind = "http";
          box.fields.monitorKind = "http";
        }
        return [
          field("project", "Project id"),
          field("name", "Project name"),
          el("button", {
            type: "button",
            "data-action": "save-project",
            text: "Save project",
            onclick: saveProject,
          }),
          field("monitor", "Monitor id"),
          field("monitorName", "Monitor name"),
          typePicker("monitorKind", kind, types, (next) => {
            box.fields.monitorKind = next;
            draw();
          }),
          ...typeFields(),
          field("interval", "Check interval in seconds", "number", { min: "60", max: "86400" }),
          field("failure", "Failures before an alert", "number", { min: "1", max: "10" }),
          field("recovery", "Successes before recovery", "number", { min: "1", max: "10" }),
          el("p", {
            class: "small muted",
            text: "The monitor stays paused. Saving these thresholds does not start ordinary alerts.",
          }),
          el("button", {
            type: "button",
            "data-action": "save-target",
            text: "Save target",
            onclick: saveTarget,
          }),
          el("button", {
            type: "button",
            "data-action": "try-check",
            text: "Try this check",
            onclick: tryCheck,
          }),
          el("button", {
            type: "button",
            "data-action": "save-check",
            text: "Save check",
            onclick: saveCheck,
          }),
        ];
      }
      if (stage === "alerts") {
        const cancelled = status && status.join === "invitation_cancelled";
        return [
          el("p", {
            class: "small",
            text:
              status && status.sender
                ? "A dedicated sender is already saved. Generating again keeps that sender."
                : "A dedicated sender is generated for this project. Do not paste a personal Nostr private key.",
          }),
          el("button", {
            type: "button",
            "data-action": "generate-sender",
            text: "Generate a dedicated sender",
            disabled: box.busy,
            onclick: generateSender,
          }),
          el(
            "details",
            {},
            el("summary", { text: "Advanced" }),
            field("nsec", "Import a dedicated sender", "password"),
            el("button", {
              type: "button",
              "data-action": "import-sender",
              text: "Import dedicated sender",
              onclick: importSender,
            }),
          ),
          field("recipient", "Recipient Nostr public key"),
          el(
            "fieldset",
            {},
            el("legend", { class: "small", text: "Conversation" }),
            el(
              "label",
              { class: "small" },
              el("input", {
                type: "radio",
                name: "conversation",
                value: "direct",
                checked: box.fields.conversation !== "group",
                onchange: () => {
                  box.fields.conversation = "direct";
                  const saved = readProgress();
                  const draft = Object.assign({}, saved.draft || {});
                  draft.conversation = "direct";
                  writeProgress(Object.assign({}, saved, { draft: draft }));
                  draw();
                },
              }),
              " Direct conversation",
            ),
            el(
              "label",
              { class: "small" },
              el("input", {
                type: "radio",
                name: "conversation",
                value: "group",
                checked: box.fields.conversation === "group",
                onchange: () => {
                  box.fields.conversation = "group";
                  const saved = readProgress();
                  const draft = Object.assign({}, saved.draft || {});
                  draft.conversation = "group";
                  writeProgress(Object.assign({}, saved, { draft: draft }));
                  draw();
                },
              }),
              " Explicit group",
            ),
          ),
          box.fields.conversation === "group" ? field("groupName", "Group name") : null,
          el("button", {
            type: "button",
            "data-action": "save-recipient",
            text: "Save recipient",
            disabled: box.busy,
            onclick: saveRecipient,
          }),
          el("p", {
            text: cancelled
              ? "The invitation was cancelled. Setup does not open another conversation."
              : status && status.conversation === "group"
                ? "Establish the group on the authority. A group name saved only here is not a conversation."
                : "Establish the direct conversation on the authority.",
          }),
          cancelled
            ? null
            : el("button", {
                type: "button",
                "data-action": "establish",
                text: "Establish the conversation",
                onclick: establish,
              }),
          el("p", { text: acceptanceCopy(status) }),
          el("p", {
            class: "small",
            text: "Push readiness is shown separately from whether the recipient has joined.",
          }),
          el("p", {
            text:
              status && status.recipientTokenReady === true
                ? "A push token is ready."
                : "No push token is ready.",
          }),
        ];
      }
      if (box.step === "test") {
        const lines = deliveryLines();
        const established = status && status.conversationAuthority === "established";
        return [
          el("p", {
            text: "The test alert is sent only when you press the button. It does not enable monitoring.",
          }),
          el("button", {
            type: "button",
            "data-action": "send-test",
            text: "Send the test alert",
            disabled: established ? false : true,
            onclick: sendTest,
          }),
          el("p", { "data-delivery": "relay", text: "Relay acceptance: " + lines.relay + "." }),
          el("p", {
            "data-delivery": "push",
            text: "Push-trigger acceptance: " + lines.push + ".",
          }),
          el("p", {
            "data-delivery": "phone",
            text: "Physical phone delivery is separate and was not observed.",
          }),
        ];
      }
      const lines = deliveryLines();
      const accepted = lines.relay === "accepted" && lines.push === "accepted";
      return [
        el("p", {
          text: "Ordinary alerts stay paused until you enable monitoring. Relay acceptance and push-trigger acceptance are not phone delivery.",
        }),
        el("p", { text: "Relay acceptance: " + lines.relay + "." }),
        el("p", { text: "Push-trigger acceptance: " + lines.push + "." }),
        el("p", { text: "Physical phone delivery is separate and was not observed." }),
        el("button", {
          type: "button",
          "data-action": "enable",
          text:
            status && status.monitoring === "enabled"
              ? "Open the project dashboard"
              : "Enable monitoring",
          disabled: status && status.monitoring === "enabled" ? false : !accepted,
          onclick: () => enableMonitoring(false),
        }),
        el("p", {
          class: "notice warn",
          text: "Enabling monitoring without an accepted test can page the recipient before a relay and a push trigger have accepted a test alert. Physical phone delivery is still separate.",
        }),
        el(
          "label",
          { class: "small" },
          el("input", {
            type: "checkbox",
            "data-action": "override",
            checked: box.override,
            onchange: (event) => {
              box.override = event.target.checked;
              draw();
            },
          }),
          " I understand and want to enable monitoring without an accepted test",
        ),
        el("button", {
          type: "button",
          "data-action": "enable-override",
          text: "Enable without an accepted test",
          disabled: box.override ? false : true,
          onclick: () => enableMonitoring(true),
        }),
      ];
    }
    function draw() {
      if (
        box.token &&
        box.status &&
        box.status.thresholdsSet === true &&
        box.status.sender !== true &&
        !box.senderAsked &&
        !box.senderRunning &&
        !box.busy
      ) {
        box.senderAsked = true;
        box.busy = true;
        box.startSender = true;
      }
      const limit = box.status ? rank(furthest(box.status)) : 0;
      const children = [
        el(
          "div",
          { class: "setup-brand row" },
          brand("lockup"),
          el("button", {
            type: "button",
            "data-key": "theme",
            text:
              storedTheme() === "system"
                ? "Theme: system"
                : storedTheme() === "light"
                  ? "Theme: light"
                  : "Theme: dark",
            onclick: () => {
              const current = storedTheme();
              const next = current === "system" ? "light" : current === "light" ? "dark" : "system";
              applyTheme(next);
              draw();
            },
          }),
        ),
        el("h1", { text: "Set up a project" }),
        el("p", {
          class: "small muted",
          text: "Direct conversation is the default. A group is used only when you ask for one, and only the authority can establish it. This page does not send a test alert until you press Send the test alert. It does not enable monitoring until you press Enable monitoring. Saving again keeps the same sender. Physical phone delivery is separate.",
        }),
      ];
      if (!box.token) {
        children.push(
          field("token", "Operator token", "password"),
          el("button", {
            type: "button",
            "data-action": "continue",
            text: "Continue",
            onclick: async () => {
              box.token = value("token");
              storeToken(box.token);
              state.token = box.token;
              await loadRuntime();
              await loadStatus(false);
              box.step = furthest(box.status);
              draw();
            },
          }),
        );
      } else {
        children.push(
          el(
            "ol",
            { class: "setup-steps" },
            [
              ["project", "Service", 0],
              ["sender", "Where alerts go", 3],
              ["test", "Send a test", 7],
              ["enable", "Turn on", 8],
            ].map((item, index) =>
              el(
                "li",
                {},
                el("button", {
                  type: "button",
                  text: index + 1 + ". " + item[1],
                  "data-step": item[0],
                  "aria-current": stageOf(box.step) === stageOf(item[0]) ? "step" : false,
                  "aria-disabled": item[2] > limit ? "true" : "false",
                  onclick: () => {
                    box.step = item[0];
                    box.focusStep = true;
                    draw();
                  },
                }),
              ),
            ),
          ),
          el("h2", { id: "setup-heading", tabindex: "-1", text: heading(box.step) }),
          ...stepPanel(),
        );
      }
      if (box.note) {
        children.push(
          el(
            "p",
            {
              class:
                box.noteKind === "bad"
                  ? "notice bad"
                  : box.noteKind === "ok"
                    ? "notice ok"
                    : "notice warn",
              role: box.noteKind === "bad" ? "alert" : "status",
              "aria-live": "polite",
            },
            explainNode(box.note),
            explain(box.note) !== box.note
              ? el("span", { class: "small mono", text: " " + box.note })
              : null,
          ),
        );
      }
      if (box.status && box.status.summary) {
        children.push(
          el(
            "details",
            {},
            el("summary", { text: "Technical detail" }),
            el("p", { text: box.status.summary }),
          ),
        );
      }
      children.push(
        el("p", { class: "small" }, el("a", { href: "/dashboard", text: "Dashboard" })),
      );
      replace(
        app,
        el(
          "section",
          {
            class: "card setup-card",
            "data-ready":
              box.status && box.status.thresholdsSet
                ? "check"
                : box.status && box.status.target
                  ? "target"
                  : box.status && box.status.project
                    ? "project"
                    : "",
            "data-project": (box.status && box.status.project && box.projectId) || "",
            "data-monitor": (box.status && box.status.monitorId) || "",
            "data-busy": box.busy ? "true" : "false",
          },
          el("div", { class: "body" }, children),
        ),
      );
      if (box.focusStep) {
        const headingNode = document.getElementById("setup-heading");
        if (headingNode) headingNode.focus();
        box.focusStep = false;
      }
      const lines = deliveryLines();
      const waiting =
        box.step === "test" && (lines.relay === "waiting" || lines.push === "waiting");
      if (waiting) armPoll();
      else if (box.step !== "test") stopPoll();
      if (box.startSender && !box.senderRunning) {
        box.startSender = false;
        generateSender();
      }
    }
    function heading(step) {
      const stage = stageOf(step);
      if (stage === "service") return "Service";
      if (stage === "alerts") return "Where alerts go";
      if (stage === "test") return "Test alert";
      return "Monitoring";
    }
    async function loadRuntime() {
      try {
        const result = await api("/v1/operator/settings");
        if (result.ok && result.data && result.data.runtime) box.runtime = result.data.runtime;
      } catch {
        /* A later onboarding read still hides native-only types on Cloudflare. */
      }
    }
    state.token = box.token;
    if (box.token) {
      loadRuntime()
        .then(
          () => loadStatus(false),
          () => loadStatus(false),
        )
        .then(() => {
          box.step = furthest(box.status);
          draw();
        }, draw);
    } else draw();
  }

  if (view === "setup") startSetup();
})();
