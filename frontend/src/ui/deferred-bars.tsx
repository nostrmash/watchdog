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
    if (detail) {
      setVisible(true);
      return;
    }
    const node = ref.current;
    if (node) setVisible(nearViewport(node));
  }, [detail]);
  useEffect(() => {
    if (detail) return;
    const node = ref.current;
    if (!node || typeof IntersectionObserver === "undefined") {
      setVisible(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        setVisible(entries.some((entry) => entry.isIntersecting));
      },
      { rootMargin: "240px 0px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [detail]);
  return (
    <span ref={ref} className={visible ? "bars-live" : "bars-placeholder"}>
      {visible ? (
        (bars(firstDay, daily, detail) as ReactNode)
      ) : (
        <span role="img" aria-label="Daily uptime, last 90 days">
          90-day uptime
        </span>
      )}
    </span>
  );
}
