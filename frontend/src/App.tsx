import { useOperator } from "./console/operator";
import { SignInView } from "./console/pieces";
import { DashboardView, LoadingDashboard, sectionTitle } from "./console/shell";
import { useOverviewQuery } from "./query/hooks";

export function App() {
  const { state } = useOperator();
  useOverviewQuery(false);
  const title = state.token && state.overview ? sectionTitle() + " \u00b7 Watchdog" : "Watchdog";
  if (document.title !== title) document.title = title;
  if (!state.token) return <SignInView />;
  if (!state.overview) return <LoadingDashboard />;
  return <DashboardView />;
}
