import type { LucideIcon } from "lucide-react";
import {
  Activity,
  Bell,
  Check,
  ChevronRight,
  HeartPulse,
  Info,
  LayoutGrid,
  PanelLeftClose,
  PanelLeftOpen,
  Pause,
  RefreshCw,
  Settings,
  Shield,
  Sun,
  TriangleAlert,
} from "lucide-react";

const ICONS: Record<string, LucideIcon> = {
  overview: LayoutGrid,
  monitors: Activity,
  incidents: TriangleAlert,
  security: Shield,
  notifications: Bell,
  system: HeartPulse,
  settings: Settings,
  refresh: RefreshCw,
  theme: Sun,
  collapse: PanelLeftClose,
  expand: PanelLeftOpen,
  chevron: ChevronRight,
  check: Check,
  alert: TriangleAlert,
  info: Info,
  pause: Pause,
};

export function icon(name: string, kind?: string) {
  const Glyph = ICONS[name] || LayoutGrid;
  return (
    <Glyph
      className={kind || "nav-icon"}
      size={16}
      strokeWidth={1.5}
      aria-hidden="true"
      focusable="false"
    />
  );
}
