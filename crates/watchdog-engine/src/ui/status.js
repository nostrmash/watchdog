(() => {
  "use strict";
  const { view, app, el, replace, percent, clock, bars, notice, brand } = document.watchdogUi;
  /* ---------------------------------------------------------------- */
  /* Public status page                                                */
  /* ---------------------------------------------------------------- */

  const PUBLIC_STATUS = {
    operational: ["ok", "Operational"],
    degraded: ["warn", "Degraded"],
    outage: ["bad", "Outage"],
    maintenance: ["info", "Maintenance"],
    unknown: ["", "No data"],
  };

  const PUBLIC_BANNER = {
    operational: "All services are operational",
    degraded: "Some services are degraded",
    outage: "Some services are down",
    maintenance: "Some services are under maintenance",
    unknown: "Current status is not known",
  };

  function publicService(firstDay, monitor) {
    const [kind, label] = PUBLIC_STATUS[monitor.status] || PUBLIC_STATUS.unknown;
    const days = Array.isArray(monitor.dailyUptime) ? monitor.dailyUptime.length : 0;
    return el(
      "div",
      { class: "service" },
      el(
        "div",
        { class: "row" },
        el("strong", { class: "grow", text: monitor.name }),
        el("span", { class: "pill " + kind, text: label }),
      ),
      bars(firstDay, monitor.dailyUptime),
      el(
        "div",
        { class: "legend small muted" },
        el("span", { class: "wide", text: days + " days ago" }),
        el("span", { class: "narrow", text: Math.min(days, 30) + " days ago" }),
        el("span", {
          class: "num",
          text: percent(monitor.uptime && monitor.uptime["90d"]) + " over 90 days",
        }),
        el("span", { text: "Today" }),
      ),
    );
  }

  function renderPublic(data, failure) {
    const title = (data && data.title) || document.title;
    const children = [
      el("div", { class: "topbar" }, brand("lockup"), el("h1", { class: "grow", text: title })),
    ];
    if (failure) children.push(notice("warn", failure));
    if (data) {
      const overall = PUBLIC_STATUS[data.status] ? data.status : "unknown";
      children.push(
        el("div", {
          class: "banner " + PUBLIC_STATUS[overall][0],
          role: "status",
          text: PUBLIC_BANNER[overall],
        }),
      );
      const groups = Array.isArray(data.groups) ? data.groups : [];
      if (groups.length === 0) {
        children.push(
          el(
            "section",
            { class: "card" },
            el("p", { class: "empty", text: "No services are published on this page." }),
          ),
        );
      }
      for (const group of groups) {
        children.push(
          el(
            "section",
            { class: "card" },
            el("header", {}, el("h2", { text: group.name })),
            group.monitors.map((monitor) => publicService(data.firstDay, monitor)),
          ),
        );
      }
      children.push(
        el("footer", {
          text:
            "Updated " +
            clock(data.generatedAt) +
            ". Uptime is the share of checks that passed. Each bar is one UTC day.",
        }),
      );
    }
    replace(app, children);
  }

  async function loadPublic(previous) {
    let data = previous;
    let failure = null;
    try {
      const response = await fetch("/v1/public/status", { credentials: "omit" });
      if (response.ok) data = await response.json();
      else if (response.status === 404) {
        data = null;
        failure = "The status page is not enabled on this server.";
      } else failure = "The status could not be loaded. This page retries every minute.";
    } catch {
      failure = "The status could not be loaded. This page retries every minute.";
    }
    renderPublic(data, failure);
    return data;
  }

  async function startPublic() {
    let data = await loadPublic(null);
    setInterval(async () => {
      if (!document.hidden) data = await loadPublic(data);
    }, 60000);
  }
  if (view === "public") startPublic();
})();
