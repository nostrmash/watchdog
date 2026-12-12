# Check scheduling

Native and Cloudflare do not share a clock.

The native process wakes every 10 seconds when an enabled monitor asks for an interval under 60 seconds, and once a minute otherwise. A cycle probes only the monitors that are due. That behavior is already in `check_period`.

Cloudflare Cron Triggers use five fields and have no seconds field. `* * * * *` is the fastest expression, and it is the check cron this Worker already uses. The hourly cron is separate and does not run health checks. A catalog interval below 60 seconds does not make the Worker check more often.

A Durable Object alarm can be set in milliseconds. Cloudflare's own description is that an alarm usually runs soon after that time and can still be delayed by up to a minute during maintenance or failover. An alarm time is not a delivered check time. A handler that throws is retried a limited number of times and then stops unless it schedules the next alarm itself. The minute cron, the scheduler lease, and the D1 check cycle would still run beside it.

This repository does not add that alarm. Doing so would be a second scheduler. Drift, recovery after a killed alarm, CPU, D1 writes, overlap with the cron, and the monthly cost at a stated monitor count were not measured on an account. Sleeping inside one cron invocation to imitate a shorter interval would share that invocation's budget and would still leave the gap before the next cron. Neither shape is adopted.
