/// <reference types="vite/client" />

interface Document {
  watchdogCsp?: Array<{
    directive: string;
    blocked: string;
    source: string;
    count: number;
  }>;
}
