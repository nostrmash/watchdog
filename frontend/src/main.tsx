import { CSPProvider } from "@base-ui/react/csp-provider";
import { QueryClientProvider } from "@tanstack/react-query";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { OperatorProvider } from "./console/operator";
import { ThemeProvider } from "./console/session";
import { startOperator } from "./console/store";
import { recordCspViolations } from "./csp";
import { queryClient } from "./query/client";
import { applyTheme, storedTheme } from "./theme";
import "./styles/app.css";

recordCspViolations();
applyTheme(storedTheme());
const root = document.getElementById("app");
if (!root) throw new Error("Watchdog console root is missing");
createRoot(root).render(
  <CSPProvider disableStyleElements>
    <QueryClientProvider client={queryClient}>
      <ThemeProvider>
        <OperatorProvider start={startOperator}>
          <App />
        </OperatorProvider>
      </ThemeProvider>
    </QueryClientProvider>
  </CSPProvider>,
);
