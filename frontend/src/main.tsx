import { QueryClientProvider } from "@tanstack/react-query";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { ThemeProvider } from "./console/session";
import { recordCspViolations } from "./csp";
import { queryClient } from "./query/client";
import { applyTheme, storedTheme } from "./theme";
import "./styles/app.css";

recordCspViolations();
applyTheme(storedTheme());
const root = document.getElementById("app");
if (!root) throw new Error("Watchdog console root is missing");
createRoot(root).render(
  <QueryClientProvider client={queryClient}>
    <ThemeProvider>
      <App />
    </ThemeProvider>
  </QueryClientProvider>,
);
