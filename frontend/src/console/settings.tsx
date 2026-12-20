import { state } from "./store";
import { servicesCard } from "./settings-services";
import { alertsCard } from "./settings-alerts";
import { credentialsCard } from "./settings-credentials";
import { installationCard } from "./settings-installation";
import { historyCard } from "./settings-history";

export { alertProjects, loadAlertReadiness, loadInstallation, loadManage } from "./settings-data";

export function settingsNav() {
  const section = state.settingsSection || "services";
  return (
    <nav className="settings-nav" aria-label="Settings">
      {[
        ["services", "Services"],
        ["alerts", "Alerts"],
        ["credentials", "Credentials"],
        ["installation", "Installation"],
        ["history", "History"],
      ].map(([id, label]) => (
        <a href={"#settings/" + id} aria-current={section === id ? "page" : undefined}>
          {label}
        </a>
      ))}
    </nav>
  );
}

export function settingsPanel() {
  const section = state.settingsSection || "services";
  return [
    settingsNav(),
    section === "installation"
      ? installationCard()
      : section === "credentials"
        ? credentialsCard()
        : section === "services"
          ? servicesCard()
          : section === "history"
            ? historyCard()
            : alertsCard(),
  ];
}
