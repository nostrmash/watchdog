import { useLayoutEffect, useSyncExternalStore } from "react";
import { SignInView } from "./console/pieces";
import { DashboardView, LoadingDashboard, sectionTitle } from "./console/shell";
import { restoreFocus, startOperator, state, storeVersion, subscribe } from "./console/store";

export function App() {
  useSyncExternalStore(subscribe, storeVersion, storeVersion);
  useLayoutEffect(() => {
    startOperator();
  }, []);
  useLayoutEffect(() => {
    restoreFocus();
  });
  const title = state.token && state.overview ? sectionTitle() + " \u00b7 Watchdog" : "Watchdog";
  if (document.title !== title) document.title = title;
  if (!state.token) return <SignInView />;
  if (!state.overview) return <LoadingDashboard />;
  return <DashboardView />;
}
