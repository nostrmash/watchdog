import { useOperator } from "./console/operator";
import { SignInView } from "./console/pieces";
import { DashboardView, LoadingDashboard, sectionTitle } from "./console/shell";
import { useOperatorServer } from "./query/hooks";
import { overview } from "./query/server";

export function App() {
  const { state } = useOperator();
  useOperatorServer();
  const held = overview();
  const title = state.token && held ? sectionTitle() + " \u00b7 Watchdog" : "Watchdog";
  if (document.title !== title) document.title = title;
  if (!state.token) return <SignInView />;
  if (!held) return <LoadingDashboard />;
  return <DashboardView />;
}
