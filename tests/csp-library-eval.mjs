// Builds tiny production pages for Radix Dialog and Base UI AlertDialog,
// serves them under the operator dashboard CSP, and records every violation.
// This is an evaluation harness, not a product page. Re-running it needs the
// Radix packages that the console itself does not ship:
//   pnpm --dir frontend add -D @radix-ui/react-dialog
// Write the bundles under the system temp directory so eslint does not lint them.

import { createHash } from "node:crypto";
import { mkdirSync, writeFileSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "../frontend/node_modules/vite/dist/node/index.js";
import react from "../frontend/node_modules/@vitejs/plugin-react/dist/index.js";
import { tmpdir } from "node:os";
import { delay, launchChrome, openPage } from "./support/dashboard-harness.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const work = join(tmpdir(), "watchdog-csp-library-eval");
const THEME_BOOT =
  '(function(){try{var p=localStorage.getItem("watchdog.theme");if(p!=="light"&&p!=="dark")p="system";document.documentElement.setAttribute("data-theme",p);document.documentElement.style.colorScheme=p==="system"?"light dark":p;}catch(e){}})();';

function sha256Base64(text) {
  return createHash("sha256").update(text).digest("base64");
}

const POLICY =
  "default-src 'none'; script-src 'sha256-" +
  sha256Base64(THEME_BOOT) +
  "' 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const pages = {
  radix: {
    html: `<!doctype html><html><head><meta charset="utf-8"><script>${THEME_BOOT}</script><link rel="stylesheet" href="./eval.css"><script type="module" src="./main.jsx"></script></head><body><div id="app"></div></body></html>`,
    entry: `
import { createRoot } from "react-dom/client";
import * as Dialog from "@radix-ui/react-dialog";
function App() {
  return (
    <Dialog.Root>
      <Dialog.Trigger id="open">Open</Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="overlay" />
        <Dialog.Content className="dialog">
          <Dialog.Title>Confirm removal</Dialog.Title>
          <Dialog.Description>The monitor stops running.</Dialog.Description>
          <Dialog.Close id="close">Cancel</Dialog.Close>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
createRoot(document.getElementById("app")).render(<App />);
`,
  },
  base: {
    html: `<!doctype html><html><head><meta charset="utf-8"><script>${THEME_BOOT}</script><link rel="stylesheet" href="./eval.css"><script type="module" src="./main.jsx"></script></head><body><div id="app"></div></body></html>`,
    entry: `
import { CSPProvider } from "@base-ui/react/csp-provider";
import { AlertDialog } from "@base-ui/react/alert-dialog";
import { createRoot } from "react-dom/client";
function App() {
  return (
    <CSPProvider disableStyleElements>
      <AlertDialog.Root>
        <AlertDialog.Trigger id="open">Open</AlertDialog.Trigger>
        <AlertDialog.Portal>
          <AlertDialog.Backdrop className="overlay" />
          <AlertDialog.Popup className="dialog">
            <AlertDialog.Title>Confirm removal</AlertDialog.Title>
            <AlertDialog.Description>The monitor stops running.</AlertDialog.Description>
            <AlertDialog.Close id="close">Cancel</AlertDialog.Close>
          </AlertDialog.Popup>
        </AlertDialog.Portal>
      </AlertDialog.Root>
    </CSPProvider>
  );
}
createRoot(document.getElementById("app")).render(<App />);
`,
  },
};

async function bundle(name) {
  const dir = join(work, name);
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "index.html"), pages[name].html);
  writeFileSync(join(dir, "main.jsx"), pages[name].entry);
  writeFileSync(
    join(dir, "eval.css"),
    ".overlay{position:fixed;inset:0;background:rgba(0,0,0,.45)}.dialog{position:fixed;top:20%;left:20%;background:#fff;padding:16px}",
  );
  await build({
    configFile: false,
    root: dir,
    plugins: [react()],
    logLevel: "error",
    resolve: {
      alias: {
        react: join(root, "frontend/node_modules/react"),
        "react-dom": join(root, "frontend/node_modules/react-dom"),
        "react/jsx-runtime": join(root, "frontend/node_modules/react/jsx-runtime.js"),
        "@radix-ui/react-dialog": join(root, "frontend/node_modules/@radix-ui/react-dialog"),
        "@base-ui/react/csp-provider": join(
          root,
          "frontend/node_modules/@base-ui/react/csp-provider",
        ),
        "@base-ui/react/alert-dialog": join(
          root,
          "frontend/node_modules/@base-ui/react/alert-dialog",
        ),
      },
    },
    build: {
      outDir: join(dir, "dist"),
      emptyOutDir: true,
      sourcemap: false,
      rollupOptions: {
        input: join(dir, "index.html"),
        output: {
          entryFileNames: name + ".js",
          assetFileNames: "[name][extname]",
        },
      },
    },
  });
}

function serve(name) {
  const dir = join(work, name, "dist");
  const server = createServer((request, response) => {
    const url = new URL(request.url || "/", "http://127.0.0.1");
    const file =
      url.pathname === "/" || url.pathname === "/index.html" ? "index.html" : url.pathname.slice(1);
    try {
      const body = readFileSync(join(dir, file));
      const type = file.endsWith(".js")
        ? "text/javascript"
        : file.endsWith(".css")
          ? "text/css"
          : "text/html; charset=utf-8";
      response.writeHead(200, {
        "content-type": type,
        "content-security-policy": POLICY,
      });
      response.end(body);
    } catch {
      response.writeHead(404);
      response.end("missing");
    }
  });
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      resolve({ server, url: "http://127.0.0.1:" + server.address().port });
    });
  });
}

async function exercise(launched, name) {
  const hosted = await serve(name);
  const page = await openPage(launched, hosted.url + "/", { signedIn: false, theme: "light" });
  await page.eval(`(() => {
    window.__csp = [];
    document.addEventListener("securitypolicyviolation", (event) => {
      window.__csp.push({
        directive: event.effectiveDirective || event.violatedDirective,
        blocked: event.blockedURI,
      });
    });
  })()`);
  await page.wait(`document.getElementById("open") !== null`);
  await page.eval(`document.getElementById("open").click()`);
  await page.wait(`document.getElementById("close") !== null`);
  await delay(200);
  const result = await page.eval(`({
    styles: [...document.querySelectorAll("style")].map((node) => ({
      nonce: node.getAttribute("nonce"),
      text: (node.textContent || "").slice(0, 180),
    })),
    inline: [...document.querySelectorAll("[style]")].map((node) => node.getAttribute("style")),
    csp: window.__csp,
    locked: document.body.getAttribute("data-scroll-locked"),
  })`);
  await page.send("Page.close").catch(() => {});
  hosted.server.close();
  return result;
}

rmSync(work, { recursive: true, force: true });
mkdirSync(work, { recursive: true });
await bundle("radix");
await bundle("base");
const launched = await launchChrome();
const report = {
  policy: POLICY,
  radix: await exercise(launched, "radix"),
  base: await exercise(launched, "base"),
};
await launched.close();
writeFileSync(join(work, "report.json"), JSON.stringify(report, null, 2));
process.stdout.write(JSON.stringify(report, null, 2) + "\n");
