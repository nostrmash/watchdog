# Possible managed Watchdog service

Watchdog's own code is public-domain software under the Unlicense. Operators can run it on their own infrastructure or deploy it to Cloudflare to monitor configured services and send Marmot alerts, with optional NIP-17 and Telegram routes. Deployments can monitor other projects through their own configuration. The existing Cloudflare production deployment has qualified granular Marmot persistence, recovery, maintenance and compatible rollback.

A future managed offering could provide customer-configured monitoring, encrypted alert delivery, managed upgrades and operational recovery through a subscription. Subscription would pay for the managed service and support. Self-hosting remains available.

The current foundation includes per-project protocol authority, selective persistence, bounded operation-level work, autonomous maintenance, admission and settlement reserves, and independently observed scheduler progress across projects. These results characterize the qualified deployment and workloads. They do not establish a launched or qualified shared multi-tenant service.

A managed product would still need customer onboarding and provisioning, tenant ownership and isolation across all components, per-customer monitoring configuration, identity and credential management, usage accounting and proportionate quotas, billing, export and deprovisioning. Aggregate scheduler and infrastructure capacity, reliability and support expectations also require qualification. The operator of a managed service would handle monitoring configuration and have access to alert content before encrypting it for delivery.

Start with a small, deliberately scoped managed service using the existing deployment architecture where practical. Measure customer requirements and resource consumption before designing broader shared infrastructure. Pricing, launch dates and service commitments have not been established.
