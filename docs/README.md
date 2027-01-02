# Documentation

| Document                                 | Description                                                         |
| ---------------------------------------- | ------------------------------------------------------------------- |
| [marmot-push.md](marmot-push.md)         | Primary alert delivery to WhiteNoise and recorded push evidence.    |
| [acceptance.md](acceptance.md)           | Verify a Marmot alert on the recipient’s phone.                     |
| [architecture.md](architecture.md)       | Runtime, state, incident rules, and notification delivery.          |
| [configuration.md](configuration.md)     | Marmot routing, optional NIP-17 and Telegram, and monitor settings. |
| [deployment.md](deployment.md)           | Workers plan, D1, environments, deploy, and rollback.               |
| [operations.md](operations.md)           | HTTP routes, test alerts, silence, and the rollout checklist.       |
| [security.md](security.md)               | Probe policy, credentials, heartbeats, redaction, and licenses.     |
| [integrations.md](integrations.md)       | Readiness endpoints and signed heartbeats for any application.      |
| [delivery-states.md](delivery-states.md) | Canonical outbox, message, and push state names.                    |
| [internal/](internal/README.md)          | Engineering records from the Rust rewrite. Not operator guidance.   |
| [../CONTRIBUTING.md](../CONTRIBUTING.md) | Checks to run before a pull request.                                |
| [../SECURITY.md](../SECURITY.md)         | Private vulnerability reports.                                      |

Start with the [README](../README.md) for install and commands.

See [Marmot persistence lifecycle](marmot-persistence-lifecycle.md) for the qualified Cloudflare profile, retention and rollback. The [earlier assessment](marmot-persistence-assessment.md) records historical design work. See the [managed service assessment](hosted-service-assessment.md) for possible future product direction.
