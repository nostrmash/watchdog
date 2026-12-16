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

use watchdog_core::hosted::{
    plan_provision, restore_isolated, status_provision, wrangler_d1_create, CloudflareAccount,
    HostedLedger, ProvisionPlan, RestoreTarget,
};
use watchdog_native::cloudflare_provider::HttpCloudflareInvoker;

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
        "restore" => restore(&args),
        "destroy" => destroy(&args),
        "wrangler-d1-create" => {
            let plan = plan_from(&args)?;
            let command = wrangler_d1_create(&plan)?;
            Ok(command.args.join(" "))
        }
        _ => Err(
            "usage: watchdog-hosted plan|apply|status|upgrade|restore|destroy|wrangler-d1-create"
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
    if !flag(args, "--execute") {
        return Ok("dry run: schema was not recorded".to_string());
    }
    let refs: Vec<&str> = schema.iter().map(String::as_str).collect();
    let mut ledger = load(args)?;
    let check = ledger.upgrade(&plan, &refs, false)?;
    save(args, &ledger)?;
    Ok(format!("pending {}", check.pending.len()))
}

fn restore(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let schema = schema_from(args)?;
    let backup = value(args, "--backup")?;
    if !flag(args, "--execute") {
        return Ok("dry run: restore was not written".to_string());
    }
    let refs: Vec<&str> = schema.iter().map(String::as_str).collect();
    let document =
        fs::read_to_string(&backup).map_err(|_| "backup could not be read".to_string())?;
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

fn destroy(args: &[String]) -> Result<String, String> {
    let plan = plan_from(args)?;
    let mut ledger = load(args)?;
    let confirm = flag(args, "--execute") && flag(args, "--confirm-destroy");
    ledger.destroy(&plan, confirm)?;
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

        let destroy = args(&[
            "destroy",
            "--customer",
            "ada",
            "--name",
            "Ada",
            "--ledger",
            ledger,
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
}
