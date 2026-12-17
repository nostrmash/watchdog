//! Operator commands for one dedicated hosted stack.
//!
//! `apply` and `destroy` change a local ledger only when `--execute` is set.
//! Destroy also requires `--confirm-destroy`. The ledger is not the production
//! installation. A plan that names that installation is refused before the
//! ledger is written.

use std::env;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use std::time::{SystemTime, UNIX_EPOCH};

use watchdog_core::hosted::{
    accept_offboard_export, customer_wrangler_toml, database_id_for_stack, plan_provision,
    plan_upgrade, require_applied_customer, restore_isolated, run_wrangler, status_provision,
    wrangler_d1_create, wrangler_d1_execute_file, wrangler_d1_export, wrangler_d1_migrations_apply,
    wrangler_deploy, CloudflareAccount, HostedLedger, ProvisionPlan, RestoreTarget, SchemaTarget,
};
use watchdog_core::operational_backup::{
    backup_matches_live, is_operational_backup, open_operational_backup,
    operational_restore_sql_batches, OFFBOARD_BACKUP_MAX_AGE_MS,
};
use watchdog_native::cloudflare_provider::HttpCloudflareInvoker;
use watchdog_store::{
    apply_hosted_migration, import_wrangler_sql_dump, read_migration_ids, SqliteStore, MIGRATIONS,
};

fn main() -> ExitCode {
    match run(env::args().skip(1).collect()) {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

fn run(args: Vec<String>) -> Result<String, String> {
    let command = args.first().map(String::as_str).unwrap_or("");
    match command {
        "plan" => {
            let plan = plan_from(&args)?;
            Ok(format!(
                "{}\n{}\n{}",
                plan.worker_name, plan.d1_name, plan.marmot_namespace
            ))
        }
        "apply" => apply(&args),
        "status" => {
            let plan = plan_from(&args)?;
            let ledger = load(&args)?;
            let record = ledger.status(&plan)?;
            Ok(if record.applied {
                "applied".to_string()
            } else {
                "not applied".to_string()
            })
        }
        "upgrade" => upgrade(&args),
        "backup" => backup(&args),
        "restore" => restore(&args),
        "destroy" => destroy(&args),
        "wrangler-d1-create" => {
            let plan = plan_from(&args)?;
            let command = wrangler_d1_create(&plan)?;
            Ok(command.args.join(" "))
        }
        "d1-migrations-apply" => d1_migrations_apply(&args),
        "d1-export" => d1_export(&args),
        "remote-restore" => remote_restore(&args),
        "deploy" => deploy_worker(&args),
        "refresh" => refresh_stack(&args),
        "activate" => activate(&args),
        _ => Err(
            "usage: watchdog-hosted plan|apply|status|deploy|refresh|activate|upgrade|backup|restore|remote-restore|destroy|wrangler-d1-create|d1-migrations-apply|d1-export"
                .into(),
        ),
    }
}

fn apply(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let mut ledger = load(args)?;
    let provider = provider(args)?;
    if !flag(args, "--execute") {
        let record = match provider.as_str() {
            "cloudflare" => {
                let account_id = account_id(args)?;
                let mut invoker = HttpCloudflareInvoker::from_env()?;
                let mut account = CloudflareAccount::new(&account_id, &mut invoker);
                status_provision(&plan, &mut account)?
            }
            _ => ledger.status(&plan)?,
        };
        return Ok(if record.applied {
            "dry run: already applied".to_string()
        } else {
            "dry run: not applied".to_string()
        });
    }
    let record = match provider.as_str() {
        "cloudflare" => {
            let account_id = account_id(args)?;
            let mut invoker = HttpCloudflareInvoker::from_env()?;
            let mut account = CloudflareAccount::new(&account_id, &mut invoker);
            ledger.execute_with(&plan, &mut account)?
        }
        _ => ledger.execute(&plan)?,
    };
    save(args, &ledger)?;
    Ok(if record.applied {
        "applied".to_string()
    } else {
        "not applied".to_string()
    })
}

fn upgrade(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let schema = schema_from(args)?;
    let scripts = migration_scripts(&schema)?;
    let has_database = args.iter().any(|item| item == "--database");
    if !flag(args, "--execute") {
        if !has_database {
            return Ok("dry run: schema was not applied".to_string());
        }
        let path = database_path(args)?;
        let applied = read_migration_ids(Path::new(&path))
            .map_err(|_| "operational database could not be opened".to_string())?;
        let applied_refs: Vec<&str> = applied.iter().map(String::as_str).collect();
        let binary: Vec<&str> = scripts.iter().map(|(id, _)| *id).collect();
        let pending = plan_upgrade(&applied_refs, &binary)?;
        return Ok(format!("dry run: pending {}", pending.len()));
    }
    if !has_database {
        return Err("--database is required".into());
    }
    let path = database_path(args)?;
    let mut ledger = load(args)?;
    let mut target = SqliteSchema { path };
    let outcome = ledger.apply_schema(&plan, &scripts, &mut target, false);
    save(args, &ledger)?;
    let check = outcome?;
    Ok(format!("applied {}", check.pending.len()))
}

struct SqliteSchema {
    path: String,
}

impl SchemaTarget for SqliteSchema {
    fn applied_ids(&mut self) -> Result<Vec<String>, String> {
        read_migration_ids(Path::new(&self.path))
            .map_err(|_| "operational database could not be opened".to_string())
    }

    fn apply_migration(&mut self, id: &str, sql: &str) -> Result<(), String> {
        apply_hosted_migration(Path::new(&self.path), id, sql)
            .map_err(|_| format!("migration {id} was not applied"))
    }
}

fn migration_scripts(ids: &[String]) -> Result<Vec<(&'static str, &'static str)>, String> {
    if ids.len() > MIGRATIONS.len() {
        return Err("schema_unsupported".into());
    }
    let mut scripts = Vec::with_capacity(ids.len());
    for (index, id) in ids.iter().enumerate() {
        let (name, sql) = MIGRATIONS[index];
        if name != id {
            return Err("schema_unsupported".into());
        }
        scripts.push((name, sql));
    }
    Ok(scripts)
}

fn d1_migrations_apply(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let config_path = value(args, "--wrangler-config")?;
    let config_text = fs::read_to_string(&config_path)
        .map_err(|_| "wrangler config could not be read".to_string())?;
    let command = wrangler_d1_migrations_apply(&plan, &config_path, &config_text)?;
    if !flag(args, "--execute") {
        return Ok(format!("dry run: {}", command.args.join(" ")));
    }
    run_wrangler(&command, true, &mut |argv| {
        let status = std::process::Command::new("npx")
            .arg("wrangler")
            .args(argv)
            .status()
            .map_err(|_| "wrangler could not be started".to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("wrangler did not apply the migrations".into())
        }
    })?;
    Ok("migrations applied".to_string())
}

fn d1_export(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let config_path = value(args, "--wrangler-config")?;
    let output_path = value(args, "--output")?;
    let config_text = fs::read_to_string(&config_path)
        .map_err(|_| "wrangler config could not be read".to_string())?;
    let command = wrangler_d1_export(&plan, &config_path, &config_text, &output_path)?;
    if !flag(args, "--execute") {
        return Ok(format!("dry run: {}", command.args.join(" ")));
    }
    execute_wrangler(&command, "wrangler did not export the database")?;
    Ok("exported".to_string())
}

fn execute_wrangler(
    command: &watchdog_core::hosted::WranglerCommand,
    failure: &str,
) -> Result<(), String> {
    run_wrangler(command, true, &mut |argv| {
        let status = std::process::Command::new("npx")
            .arg("wrangler")
            .args(argv)
            .status()
            .map_err(|_| "wrangler could not be started".to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(failure.into())
        }
    })
}

fn remote_restore(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let backup = value(args, "--backup")?;
    let config_path = wrangler_config_path(args)?;
    let config_text = fs::read_to_string(&config_path)
        .map_err(|_| "wrangler config could not be read".to_string())?;
    let ledger = load(args)?;
    let record = ledger.status(&plan)?;
    require_applied_customer(&plan, &record)?;
    let document =
        fs::read_to_string(&backup).map_err(|_| "backup could not be read".to_string())?;
    if !is_operational_backup(&document) {
        return Err("backup version is not accepted".into());
    }
    let schema: Vec<&str> = MIGRATIONS.iter().map(|(id, _)| *id).collect();
    let opened = open_operational_backup(&document, &plan.customer_id, &schema)?;
    if !opened.monitoring_paused {
        return Err("restore would activate monitoring".into());
    }
    let batches = operational_restore_sql_batches(&opened)?;
    let work = std::env::temp_dir().join(format!(
        "watchdog-remote-restore-{}-{}",
        plan.customer_id,
        std::process::id()
    ));
    fs::create_dir_all(&work).map_err(|_| "restore sql was not written".to_string())?;
    let mut commands = Vec::with_capacity(batches.len());
    for (index, batch) in batches.iter().enumerate() {
        let file = work.join(format!("batch-{index}.sql"));
        fs::write(&file, batch).map_err(|_| "restore sql was not written".to_string())?;
        let path = file
            .to_str()
            .ok_or_else(|| "restore sql was not written".to_string())?;
        let command = wrangler_d1_execute_file(&plan, &config_path, &config_text, path)?;
        commands.push(command);
    }
    if !flag(args, "--execute") {
        let joined = commands
            .iter()
            .map(|command| command.args.join(" "))
            .collect::<Vec<_>>()
            .join("\n");
        return Ok(format!("dry run: {joined}"));
    }
    for command in &commands {
        execute_wrangler(command, "wrangler did not restore the database")?;
    }
    Ok(format!("restored {} batch(es)", batches.len()))
}

fn live_operational_export_from_remote(
    plan: &ProvisionPlan,
    args: &[String],
    created_at: i64,
) -> Result<String, String> {
    if args.iter().any(|item| item == "--database") {
        return Err(
            "cloudflare destroy compares the export to a fresh remote D1 export, not --database"
                .into(),
        );
    }
    let config_path = wrangler_config_path(args)?;
    let config_text = fs::read_to_string(&config_path)
        .map_err(|_| "wrangler config could not be read".to_string())?;
    let work = std::env::temp_dir().join(format!(
        "watchdog-offboard-live-{}-{}",
        plan.customer_id,
        std::process::id()
    ));
    fs::create_dir_all(&work).map_err(|_| "remote database export failed".to_string())?;
    let sql = work.join("export.sql");
    let database = work.join("live.sqlite");
    let sql_path = sql
        .to_str()
        .ok_or_else(|| "remote database export failed".to_string())?;
    let command = wrangler_d1_export(plan, &config_path, &config_text, sql_path)?;
    execute_wrangler(&command, "wrangler did not export the database")?;
    import_wrangler_sql_dump(&database, &sql)
        .map_err(|_| "remote database export did not import".to_string())?;
    let store = SqliteStore::open(&database)
        .map_err(|_| "remote database export did not import".to_string())?;
    store
        .export_operational_backup(&plan.customer_id, created_at)
        .map_err(|_| "backup does not match the live database".to_string())
}

fn backup(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let database = database_path(args)?;
    let out = value(args, "--out")?;
    if !flag(args, "--execute") {
        return Ok("dry run: backup was not written".to_string());
    }
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "clock is unavailable".to_string())?
        .as_millis() as i64;
    let store = SqliteStore::open(Path::new(&database))
        .map_err(|_| "operational database could not be opened".to_string())?;
    let document = store
        .export_operational_backup(&plan.customer_id, created_at)
        .map_err(|_| "backup was not written".to_string())?;
    fs::write(&out, document).map_err(|_| "backup was not written".to_string())?;
    Ok("backed up".to_string())
}

fn restore(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let backup = value(args, "--backup")?;
    if !flag(args, "--execute") {
        return Ok("dry run: restore was not written".to_string());
    }
    let document =
        fs::read_to_string(&backup).map_err(|_| "backup could not be read".to_string())?;
    if is_operational_backup(&document) {
        return restore_operational(args, &plan, &document);
    }
    let schema = schema_from(args)?;
    let refs: Vec<&str> = schema.iter().map(String::as_str).collect();
    let ledger = load(args)?;
    let record = ledger.status(&plan)?;
    let mut target = FileRestore {
        path: restore_path(args)?,
        body: String::new(),
    };
    let restored = restore_isolated(&plan, &record, &document, &refs, &mut target)?;
    if !restored.wrote_database || target.body.is_empty() {
        return Err("restore was not written".into());
    }
    Ok("restored".to_string())
}

fn restore_operational(
    args: &[String],
    plan: &ProvisionPlan,
    document: &str,
) -> Result<String, String> {
    let ledger = load(args)?;
    let record = ledger.status(plan)?;
    require_applied_customer(plan, &record)?;
    let database = database_path(args)?;
    let store = SqliteStore::open(Path::new(&database))
        .map_err(|_| "operational database could not be opened".to_string())?;
    let report = store
        .restore_operational_backup(&plan.customer_id, document)
        .map_err(|_| "restore was not written".to_string())?;
    if !report.monitoring_paused || report.tables == 0 {
        return Err("restore was not written".into());
    }
    Ok(format!("restored {} rows", report.rows))
}

fn destroy(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let mut ledger = load(args)?;
    let confirm = flag(args, "--execute") && flag(args, "--confirm-destroy");
    let provider_name = provider(args)?;
    if confirm || args.iter().any(|item| item == "--backup") {
        let path = value(args, "--backup")?;
        let export = fs::read_to_string(&path)
            .map_err(|_| "offboarding export could not be read".to_string())?;
        let schema: Vec<&str> = MIGRATIONS.iter().map(|(id, _)| *id).collect();
        accept_offboard_export(&plan, &export, &schema)?;
        if confirm {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| "clock is unavailable".to_string())?
                .as_millis() as i64;
            let live = if provider_name == "cloudflare" {
                live_operational_export_from_remote(&plan, args, now)?
            } else {
                let database = database_path(args)?;
                let store = SqliteStore::open(Path::new(&database))
                    .map_err(|_| "operational database could not be opened".to_string())?;
                store
                    .export_operational_backup(&plan.customer_id, now)
                    .map_err(|_| "backup does not match the live database".to_string())?
            };
            backup_matches_live(
                &export,
                &live,
                &plan.customer_id,
                &schema,
                now,
                OFFBOARD_BACKUP_MAX_AGE_MS,
            )?;
        }
        if provider_name == "cloudflare" {
            if !confirm {
                return Err("dry run does not delete Cloudflare resources".into());
            }
            let bound = account_id(args)?;
            let mut invoker = HttpCloudflareInvoker::from_env()?;
            let mut remote = CloudflareAccount::new(&bound, &mut invoker);
            ledger.refresh_cloudflare(&plan, &mut remote)?;
            ledger.destroy_with(&plan, true, &mut remote)?;
        } else {
            ledger.destroy_with_export(&plan, confirm, &export, &schema)?;
        }
    } else {
        ledger.destroy(&plan, false)?;
    }
    if confirm {
        save(args, &ledger)?;
    }
    Ok("destroyed".to_string())
}

struct FileRestore {
    path: String,
    body: String,
}

impl RestoreTarget for FileRestore {
    fn replace_catalog(&mut self, catalog: &str) -> Result<(), String> {
        self.body = catalog.to_string();
        let path = Path::new(&self.path);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|_| "restore directory was not created".to_string())?;
            }
        }
        fs::write(path, catalog).map_err(|_| "restore was not written".to_string())
    }

    fn apply_pending(&mut self, pending: &[String]) -> Result<(), String> {
        let note = format!("\npending {}\n", pending.len());
        self.body.push_str(&note);
        fs::write(&self.path, &self.body).map_err(|_| "restore was not written".to_string())
    }
}

fn plan_from(args: &[String]) -> Result<ProvisionPlan, String> {
    plan_provision(&value(args, "--customer")?, &value(args, "--name")?)
}

fn schema_from(args: &[String]) -> Result<Vec<String>, String> {
    let raw = value(args, "--schema")?;
    let ids: Vec<String> = raw
        .split(',')
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .collect();
    if ids.is_empty() {
        return Err("--schema is required".into());
    }
    Ok(ids)
}

fn load(args: &[String]) -> Result<HostedLedger, String> {
    let path = value(args, "--ledger")?;
    if !Path::new(&path).exists() {
        return Ok(HostedLedger::default());
    }
    let text =
        fs::read_to_string(&path).map_err(|_| "hosted ledger could not be read".to_string())?;
    HostedLedger::from_json(&text)
}

fn save(args: &[String], ledger: &HostedLedger) -> Result<(), String> {
    let path = value(args, "--ledger")?;
    fs::write(&path, ledger.to_json()).map_err(|_| "hosted ledger could not be written".to_string())
}

fn database_path(args: &[String]) -> Result<String, String> {
    let path = value(args, "--database")?;
    let name = Path::new(&path)
        .file_name()
        .and_then(|item| item.to_str())
        .unwrap_or("");
    if name == "nostr-watchdog"
        || name.contains("fbb00d08-4cd1-40a3-a4c5-437a439c1a09")
        || name.contains("b47d426a56c1400394b9006a7225c355")
    {
        return Err("restore refuses the production installation".into());
    }
    Ok(path)
}

fn restore_path(args: &[String]) -> Result<String, String> {
    let ledger = value(args, "--ledger")?;
    Ok(format!("{ledger}.restored"))
}

fn value(args: &[String], name: &str) -> Result<String, String> {
    args.iter()
        .position(|item| item == name)
        .and_then(|index| args.get(index + 1))
        .filter(|item| !item.starts_with("--"))
        .cloned()
        .ok_or_else(|| format!("{name} is required"))
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|item| item == name)
}

fn provider(args: &[String]) -> Result<String, String> {
    let name = value(args, "--provider").unwrap_or_else(|_| "memory".into());
    match name.as_str() {
        "memory" | "cloudflare" => Ok(name),
        _ => Err("--provider must be memory or cloudflare".into()),
    }
}

fn account_id(args: &[String]) -> Result<String, String> {
    let id = value(args, "--account-id")?;
    if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("--account-id must be a 32-character hex Cloudflare account id".into());
    }
    Ok(id)
}

fn deploy_worker(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let ledger = load(args)?;
    let record = ledger
        .stack(&plan)
        .ok_or_else(|| "the stack is not in this ledger".to_string())?
        .clone();
    let database_id = database_id_for_stack(&record, &plan)?;
    let account_id = account_id(args)?;
    let config_path = wrangler_config_path(args)?;
    let toml = customer_wrangler_toml(&plan, &account_id, &database_id, false)?;
    let execute = flag(args, "--execute");
    if !execute {
        return Ok("dry run: config was not written".to_string());
    }
    fs::write(&config_path, &toml)
        .map_err(|_| "customer wrangler config was not written".to_string())?;
    let command = wrangler_deploy(&config_path)?;
    let root = watchdog_root(args)?;
    run_wrangler(&command, true, &mut |wrangler_args| {
        let status = std::process::Command::new("npx")
            .arg("wrangler")
            .args(wrangler_args)
            .current_dir(&root)
            .status()
            .map_err(|_| "wrangler deploy could not be started".to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("wrangler deploy failed".into())
        }
    })?;
    let mut ledger = load(args)?;
    let mut invoker = HttpCloudflareInvoker::from_env()?;
    let mut account = CloudflareAccount::new(&account_id, &mut invoker);
    let updated = ledger.refresh_cloudflare(&plan, &mut account)?;
    if updated.applied {
        if let Err(error) = account.verify_bindings(&plan, &updated) {
            ledger.set_bindings_verified(&plan, false)?;
            save(args, &ledger)?;
            return Err(error);
        }
        ledger.set_bindings_verified(&plan, true)?;
    }
    save(args, &ledger)?;
    Ok(if updated.applied {
        "deployed and stack refreshed".to_string()
    } else {
        "deployed; stack is still incomplete".to_string()
    })
}

fn activate(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let mut ledger = load(args)?;
    let record = ledger
        .stack(&plan)
        .ok_or_else(|| "the stack is not in this ledger".to_string())?
        .clone();
    if !record.bindings_verified {
        return Err("worker bindings are not verified".into());
    }
    let database_id = database_id_for_stack(&record, &plan)?;
    let bound = if record.account_id.is_empty() {
        account_id(args)?
    } else {
        record.account_id.clone()
    };
    let toml = customer_wrangler_toml(&plan, &bound, &database_id, true)?;
    if !flag(args, "--execute") {
        return Ok("dry run: monitoring was not activated".to_string());
    }
    let config_path = wrangler_config_path(args)?;
    fs::write(&config_path, &toml)
        .map_err(|_| "customer wrangler config was not written".to_string())?;
    let command = wrangler_deploy(&config_path)?;
    let root = watchdog_root(args)?;
    run_wrangler(&command, true, &mut |wrangler_args| {
        let status = std::process::Command::new("npx")
            .arg("wrangler")
            .args(wrangler_args)
            .current_dir(&root)
            .status()
            .map_err(|_| "wrangler deploy could not be started".to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err("wrangler deploy failed".into())
        }
    })?;
    ledger.set_monitoring(&plan, true)?;
    save(args, &ledger)?;
    Ok("monitoring activated".to_string())
}

fn refresh_stack(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let account_id = account_id(args)?;
    let mut ledger = load(args)?;
    let mut invoker = HttpCloudflareInvoker::from_env()?;
    let mut account = CloudflareAccount::new(&account_id, &mut invoker);
    let record = ledger.refresh_cloudflare(&plan, &mut account)?;
    if record.applied {
        if let Err(error) = account.verify_bindings(&plan, &record) {
            ledger.set_bindings_verified(&plan, false)?;
            save(args, &ledger)?;
            return Err(error);
        }
        ledger.set_bindings_verified(&plan, true)?;
    }
    save(args, &ledger)?;
    Ok(if record.applied {
        "refreshed: applied".to_string()
    } else {
        "refreshed: not applied".to_string()
    })
}

fn wrangler_config_path(args: &[String]) -> Result<String, String> {
    value(args, "--wrangler-config").or_else(|_| {
        let ledger = value(args, "--ledger")?;
        Ok(format!("{ledger}.customer.toml"))
    })
}

fn watchdog_root(args: &[String]) -> Result<std::path::PathBuf, String> {
    if let Ok(root) = value(args, "--watchdog-root") {
        return Ok(std::path::PathBuf::from(root));
    }
    std::env::current_dir().map_err(|_| "working directory is unavailable".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_string()).collect()
    }

    #[test]
    fn the_ledger_changes_only_when_execution_is_requested() {
        let dir = std::env::temp_dir().join(format!("watchdog-hosted-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ledger = dir.join("ledger.json");
        let ledger = ledger.to_str().unwrap();
        let plan = args(&["plan", "--customer", "ada", "--name", "Ada"]);
        let planned = run(plan).unwrap();
        assert!(planned.contains("watchdog-ada"));
        assert!(!planned.contains("nostr-watchdog"));

        let dry = args(&[
            "apply",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
        ]);
        assert_eq!(run(dry).unwrap(), "dry run: not applied");
        assert!(!Path::new(ledger).exists());

        let apply = args(&[
            "apply",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--execute",
        ]);
        assert_eq!(run(apply).unwrap(), "applied");
        assert!(Path::new(ledger).exists());

        let refused = args(&[
            "destroy",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
        ]);
        assert!(run(refused).unwrap_err().contains("does not delete"));
        assert_eq!(
            run(args(&[
                "status",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger
            ]))
            .unwrap(),
            "applied"
        );

        let export = dir.join("export.json");
        let export = export.to_str().unwrap();
        let database = dir.join("customer.sqlite");
        let database = database.to_str().unwrap();
        SqliteStore::open(Path::new(database)).unwrap();
        assert_eq!(
            run(args(&[
                "backup",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--database",
                database,
                "--out",
                export,
                "--execute",
            ]))
            .unwrap(),
            "backed up"
        );
        let stale = dir.join("stale.json");
        fs::write(
            &stale,
            watchdog_core::operational_backup::seal_operational_backup(
                watchdog_core::operational_backup::OperationalBackupInput {
                    customer_id: "ada".to_string(),
                    created_at: 1,
                    schema: vec!["0001_init".to_string()],
                    tables: vec![watchdog_core::operational_backup::OperationalTable {
                        name: "monitor_state".to_string(),
                        columns: vec!["monitor_id".to_string()],
                        rows: Vec::new(),
                    }],
                },
            )
            .unwrap(),
        )
        .unwrap();
        let stale = stale.to_str().unwrap();
        assert!(run(args(&[
            "destroy",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--execute",
            "--confirm-destroy",
        ]))
        .unwrap_err()
        .contains("--backup is required"));
        assert!(run(args(&[
            "destroy",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--backup",
            stale,
            "--database",
            database,
            "--execute",
            "--confirm-destroy",
        ]))
        .is_err());
        assert_eq!(
            run(args(&[
                "status",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger
            ]))
            .unwrap(),
            "applied"
        );
        let destroy = args(&[
            "destroy",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--backup",
            export,
            "--database",
            database,
            "--execute",
            "--confirm-destroy",
        ]);
        assert_eq!(run(destroy).unwrap(), "destroyed");
        assert_eq!(
            run(args(&[
                "status",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger
            ]))
            .unwrap(),
            "not applied"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_operational_backup_restores_into_another_database() {
        let dir =
            std::env::temp_dir().join(format!("watchdog-hosted-backup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ledger = dir.join("ledger.json");
        let source = dir.join("source.sqlite");
        let target = dir.join("target.sqlite");
        let out = dir.join("backup.json");
        let ledger = ledger.to_str().unwrap();
        let source = source.to_str().unwrap();
        let target = target.to_str().unwrap();
        let out = out.to_str().unwrap();
        assert_eq!(
            run(args(&[
                "apply",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger,
                "--execute",
            ]))
            .unwrap(),
            "applied"
        );
        SqliteStore::open(Path::new(source)).unwrap();
        assert_eq!(
            run(args(&[
                "backup",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--database",
                source,
                "--out",
                out,
            ]))
            .unwrap(),
            "dry run: backup was not written"
        );
        assert!(!Path::new(out).exists());
        assert_eq!(
            run(args(&[
                "backup",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--database",
                source,
                "--out",
                out,
                "--execute",
            ]))
            .unwrap(),
            "backed up"
        );
        let restored = run(args(&[
            "restore",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--database",
            target,
            "--backup",
            out,
            "--execute",
        ]))
        .unwrap();
        assert!(restored.starts_with("restored "));
        assert!(Path::new(target).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upgrade_applies_the_named_migrations_to_the_customer_database() {
        let dir =
            std::env::temp_dir().join(format!("watchdog-hosted-upgrade-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ledger = dir.join("ledger.json");
        let database = dir.join("customer.sqlite");
        let ledger = ledger.to_str().unwrap();
        let database = database.to_str().unwrap();
        assert_eq!(
            run(args(&[
                "apply",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger,
                "--execute",
            ]))
            .unwrap(),
            "applied"
        );
        assert_eq!(
            run(args(&[
                "upgrade",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger,
                "--schema",
                "0001_init,0002_hardening",
                "--database",
                database,
            ]))
            .unwrap(),
            "dry run: pending 2"
        );
        assert!(!Path::new(database).exists());
        assert!(run(args(&[
            "upgrade",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--schema",
            "0001_init,0002_hardening",
            "--execute",
        ]))
        .unwrap_err()
        .contains("--database is required"));
        assert_eq!(
            run(args(&[
                "upgrade",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger,
                "--schema",
                "0001_init,0002_hardening",
                "--database",
                database,
                "--execute",
            ]))
            .unwrap(),
            "applied 2"
        );
        assert_eq!(
            read_migration_ids(Path::new(database)).unwrap(),
            vec!["0001_init".to_string(), "0002_hardening".to_string()]
        );
        assert_eq!(
            run(args(&[
                "upgrade",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger,
                "--schema",
                "0001_init,0002_hardening",
                "--database",
                database,
                "--execute",
            ]))
            .unwrap(),
            "applied 0"
        );
        let production = dir.join("nostr-watchdog");
        let production = production.to_str().unwrap();
        assert!(run(args(&[
            "upgrade",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--schema",
            "0001_init,0002_hardening",
            "--database",
            production,
            "--execute",
        ]))
        .is_err());
        assert!(!Path::new(production).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn d1_migrations_apply_prints_the_customer_command_and_refuses_production() {
        let dir = std::env::temp_dir().join(format!("watchdog-hosted-d1-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let config = dir.join("customer.toml");
        let generated = customer_wrangler_toml(
            &plan_provision("ada", "Ada").unwrap(),
            "0123456789abcdef0123456789abcdef",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            false,
        )
        .unwrap();
        assert!(generated.contains("HOSTED_INSTANCE = \"true\""));
        fs::write(&config, generated).unwrap();
        let config = config.to_str().unwrap();
        let printed = run(args(&[
            "d1-migrations-apply",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--wrangler-config",
            config,
        ]))
        .unwrap();
        assert!(printed.starts_with("dry run: d1 migrations apply watchdog-ada-db"));
        assert!(printed.contains("--remote"));
        assert!(!printed.contains("nostr-watchdog"));
        let blocked = dir.join("wrangler.production.toml");
        fs::write(&blocked, "database_name = \"watchdog-ada-db\"\n").unwrap();
        let blocked = blocked.to_str().unwrap();
        assert!(run(args(&[
            "d1-migrations-apply",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--wrangler-config",
            blocked,
        ]))
        .is_err());
        let incomplete = dir.join("incomplete.toml");
        fs::write(
            &incomplete,
            "name = \"watchdog-ada\"\ndatabase_name = \"watchdog-ada-db\"\ndatabase_id = \"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa\"\n",
        )
        .unwrap();
        let incomplete = incomplete.to_str().unwrap();
        assert!(run(args(&[
            "d1-migrations-apply",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--wrangler-config",
            incomplete,
        ]))
        .unwrap_err()
        .contains("incomplete"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn d1_export_prints_the_customer_command_and_refuses_production() {
        let dir =
            std::env::temp_dir().join(format!("watchdog-hosted-export-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let config = dir.join("customer.toml");
        let out = dir.join("customer.sql");
        let generated = customer_wrangler_toml(
            &plan_provision("ada", "Ada").unwrap(),
            "0123456789abcdef0123456789abcdef",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            false,
        )
        .unwrap();
        fs::write(&config, generated).unwrap();
        let printed = run(args(&[
            "d1-export",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--wrangler-config",
            config.to_str().unwrap(),
            "--output",
            out.to_str().unwrap(),
        ]))
        .unwrap();
        assert!(printed.starts_with("dry run: d1 export watchdog-ada-db"));
        assert!(printed.contains("--remote"));
        assert!(printed.contains("--output"));
        assert!(!Path::new(out.as_os_str()).exists());
        let blocked = dir.join("wrangler.production.toml");
        fs::write(&blocked, "database_name = \"watchdog-ada-db\"\n").unwrap();
        assert!(run(args(&[
            "d1-export",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--wrangler-config",
            blocked.to_str().unwrap(),
            "--output",
            out.to_str().unwrap(),
        ]))
        .is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_restore_prints_wrangler_execute_batches() {
        let dir =
            std::env::temp_dir().join(format!("watchdog-hosted-restore-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ledger = dir.join("ledger.json");
        let database = dir.join("ada.sqlite");
        let backup = dir.join("backup.json");
        let config = dir.join("customer.toml");
        let ledger = ledger.to_str().unwrap();
        let database = database.to_str().unwrap();
        let backup = backup.to_str().unwrap();
        run(args(&[
            "apply",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--execute",
        ]))
        .unwrap();
        let schema = "0001_init,0002_hardening";
        run(args(&[
            "upgrade",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--schema",
            schema,
            "--database",
            database,
            "--execute",
        ]))
        .unwrap();
        run(args(&[
            "backup",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--database",
            database,
            "--out",
            backup,
            "--execute",
        ]))
        .unwrap();
        let generated = customer_wrangler_toml(
            &plan_provision("ada", "Ada").unwrap(),
            "0123456789abcdef0123456789abcdef",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            false,
        )
        .unwrap();
        fs::write(&config, generated).unwrap();
        let printed = run(args(&[
            "remote-restore",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--backup",
            backup,
            "--wrangler-config",
            config.to_str().unwrap(),
        ]))
        .unwrap();
        assert!(printed.starts_with("dry run: d1 execute"));
        assert!(printed.contains("--remote"));
        assert!(printed.contains("--file"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deploy_and_activation_do_not_write_or_enable_monitoring_early() {
        let dir =
            std::env::temp_dir().join(format!("watchdog-hosted-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let ledger_path = dir.join("ledger.json");
        let config = dir.join("customer.toml");
        let ledger = ledger_path.to_str().unwrap();
        let config = config.to_str().unwrap();
        let plan = plan_provision("ada", "Ada").unwrap();
        let mut hosted = HostedLedger::default();
        hosted.execute(&plan).unwrap();
        let text = hosted
            .to_json()
            .replace("local-database-1", "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
        assert!(text.contains("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"));
        let mut hosted = HostedLedger::from_json(&text).unwrap();
        hosted
            .bind_account(&plan, "0123456789abcdef0123456789abcdef")
            .unwrap();
        fs::write(ledger, hosted.to_json()).unwrap();
        assert_eq!(
            run(args(&[
                "deploy",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger,
                "--account-id",
                "0123456789abcdef0123456789abcdef",
                "--wrangler-config",
                config,
            ]))
            .unwrap(),
            "dry run: config was not written"
        );
        assert!(!Path::new(config).exists());
        assert!(run(args(&[
            "activate",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
        ]))
        .unwrap_err()
        .contains("not verified"));
        assert!(!Path::new(config).exists());
        let database = dir.join("customer.sqlite");
        let export = dir.join("export.json");
        SqliteStore::open(&database).unwrap();
        assert_eq!(
            run(args(&[
                "backup",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--database",
                database.to_str().unwrap(),
                "--out",
                export.to_str().unwrap(),
                "--execute",
            ]))
            .unwrap(),
            "backed up"
        );
        let refused = run(args(&[
            "destroy",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
            "--backup",
            export.to_str().unwrap(),
            "--database",
            database.to_str().unwrap(),
            "--execute",
            "--confirm-destroy",
        ]))
        .unwrap_err();
        assert!(refused.contains("memory ledger"), "{refused}");
        assert_eq!(
            run(args(&[
                "status",
                "--customer",
                "ada",
                "--name",
                "Ada",
                "--ledger",
                ledger,
            ]))
            .unwrap(),
            "applied"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
