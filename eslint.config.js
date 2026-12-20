import js from "@eslint/js";
import tseslint from "typescript-eslint";

export default tseslint.config(
  {
    ignores: [
      "node_modules/**",
      "dist/**",
      "**/.wrangler/**",
      "crates/watchdog-worker/build/**",
      "crates/watchdog-marmot-worker/worker/build/**",
      "coverage/**",
      "**/target/**",
      "frontend/node_modules/**",
      "frontend/dist/**",
      "crates/watchdog-engine/ui-dist/**",
    ],
  },
  {
    files: ["frontend/**/*.{js,mjs,ts,tsx}"],
    languageOptions: {
      globals: {
        document: "readonly",
        fetch: "readonly",
        localStorage: "readonly",
        location: "readonly",
        sessionStorage: "readonly",
        window: "readonly",
        URLSearchParams: "readonly",
        setTimeout: "readonly",
        setInterval: "readonly",
        clearInterval: "readonly",
      },
    },
  },
  {
    files: ["tests/playwright/**/*.mjs", "playwright.config.mjs"],
    languageOptions: {
      globals: {
        document: "readonly",
        window: "readonly",
        getComputedStyle: "readonly",
        localStorage: "readonly",
        sessionStorage: "readonly",
        Node: "readonly",
        process: "readonly",
        console: "readonly",
      },
    },
  },
  {
    files: [
      "scripts/**/*.mjs",
      "tests/**/*.mjs",
      "frontend/scripts/**/*.mjs",
      "crates/watchdog-marmot-worker/worker/*.mjs",
    ],
    languageOptions: {
      globals: {
        Buffer: "readonly",
        URL: "readonly",
        clearTimeout: "readonly",
        console: "readonly",
        process: "readonly",
        setTimeout: "readonly",
      },
    },
  },
  {
    // The page script embedded in the Rust engine. It runs in a browser.
    files: ["crates/watchdog-engine/src/ui/*.js"],
    languageOptions: {
      sourceType: "script",
      globals: {
        clearInterval: "readonly",
        document: "readonly",
        fetch: "readonly",
        location: "readonly",
        localStorage: "readonly",
        sessionStorage: "readonly",
        URLSearchParams: "readonly",
        setInterval: "readonly",
        setTimeout: "readonly",
      },
    },
  },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  {
    rules: {
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", caughtErrorsIgnorePattern: "^_" },
      ],
    },
  },
);
