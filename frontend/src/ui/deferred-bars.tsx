import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { bars } from "./core";

function nearViewport(node: HTMLElement) {
  const rect = node.getBoundingClientRect();
  return rect.bottom >= -240 && rect.top <= window.innerHeight + 240;
}

export function DeferredBars({
  firstDay,
  daily,
  detail,
}: {
  firstDay: number;
  daily: unknown;
  detail?: boolean;
}) {
  const ref = useRef<HTMLSpanElement | null>(null);
  const [visible, setVisible] = useState(Boolean(detail));
  useLayoutEffect(() => {
    if (detail || visible) return;
    const node = ref.current;
    if (node && nearViewport(node)) setVisible(true);
  }, [detail, visible]);
  useEffect(() => {
    if (detail || visible) return;
    const node = ref.current;
    if (!node || typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          setVisible(true);
          observer.disconnect();
        }
      },
      { rootMargin: "240px 0px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [detail, visible]);
  if (visible) return bars(firstDay, daily, detail) as ReactNode;
  return (
    <span ref={ref} className="bars-placeholder" aria-label="Daily uptime, last 90 days">
      90-day uptime
    </span>
  );
}
