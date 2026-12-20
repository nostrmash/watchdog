/* Resolves text, control and focus contrast from computed styles. axe-core
   leaves some combinations incomplete; those nodes are measured here instead
   of being left for a person. */

export async function measureContrast(page) {
  return page.evaluate(() => {
    const parse = (value) => {
      const match = String(value).match(/rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*(\d*\.?\d+))?/i);
      if (!match) return null;
      return [
        Number(match[1]),
        Number(match[2]),
        Number(match[3]),
        match[4] === undefined ? 1 : Number(match[4]),
      ];
    };
    const channelOf = (value) => {
      const normalized = value / 255;
      return normalized <= 0.03928 ? normalized / 12.92 : ((normalized + 0.055) / 1.055) ** 2.4;
    };
    const lum = ([r, g, b]) =>
      0.2126 * channelOf(r) + 0.7152 * channelOf(g) + 0.0722 * channelOf(b);
    const mix = (front, back) => {
      const alpha = front[3];
      return [
        Math.round(front[0] * alpha + back[0] * (1 - alpha)),
        Math.round(front[1] * alpha + back[1] * (1 - alpha)),
        Math.round(front[2] * alpha + back[2] * (1 - alpha)),
        1,
      ];
    };
    const ratio = (front, back) => {
      const lighter = Math.max(lum(front), lum(back));
      const darker = Math.min(lum(front), lum(back));
      return (lighter + 0.05) / (darker + 0.05);
    };
    const backgroundOf = (node) => {
      let current = node;
      let stacked = [255, 255, 255, 1];
      const layers = [];
      while (current) {
        const color = parse(getComputedStyle(current).backgroundColor);
        if (color && color[3] > 0) layers.push(color);
        current = current.parentElement;
      }
      for (let index = layers.length - 1; index >= 0; index -= 1) {
        stacked = mix(layers[index], stacked);
      }
      return stacked;
    };
    const visible = (node) => {
      const style = getComputedStyle(node);
      const box = node.getBoundingClientRect();
      return (
        style.visibility !== "hidden" &&
        style.display !== "none" &&
        Number(style.opacity) > 0 &&
        box.width > 0 &&
        box.height > 0
      );
    };
    const inactive = (node) =>
      node.closest(":disabled, [disabled], [aria-disabled='true']") !== null;
    const failures = [];
    const checked = { text: 0, controls: 0, focus: 0 };

    for (const node of document.querySelectorAll("body *")) {
      if (!visible(node) || inactive(node)) continue;
      const text = [...node.childNodes]
        .filter((child) => child.nodeType === Node.TEXT_NODE)
        .map((child) => child.textContent.trim())
        .join("");
      if (!text) continue;
      const style = getComputedStyle(node);
      const color = parse(style.color);
      if (!color) continue;
      const background = backgroundOf(node);
      const painted = color[3] < 1 ? mix(color, background) : color;
      const size = Number.parseFloat(style.fontSize);
      const weight = Number(style.fontWeight) || 400;
      const large = size >= 18 || (size >= 14 && weight >= 700);
      const needed = large ? 3 : 4.5;
      const measured = ratio(painted, background);
      checked.text += 1;
      if (measured + 0.01 < needed) {
        failures.push({
          kind: "text",
          needed,
          measured: Number(measured.toFixed(2)),
          text: text.slice(0, 80),
          selector:
            node.tagName.toLowerCase() +
            (node.className
              ? "." + String(node.className).trim().split(/\s+/).slice(0, 2).join(".")
              : ""),
        });
      }
    }

    /* Decorative borders are not the accessible name of a labelled control.
       Icon-only controls still need 3:1 against the adjacent surface. */
    for (const node of document.querySelectorAll("button, a[href], input, select, textarea")) {
      if (!visible(node)) continue;
      const named = (node.getAttribute("aria-label") || node.textContent || "").trim();
      if (named) continue;
      const style = getComputedStyle(node);
      const color = parse(style.color);
      const background = backgroundOf(node);
      if (!color) continue;
      const painted = color[3] < 1 ? mix(color, background) : color;
      const measured = ratio(painted, background);
      checked.controls += 1;
      if (measured + 0.01 < 3) {
        failures.push({
          kind: "control",
          needed: 3,
          measured: Number(measured.toFixed(2)),
          text: node.tagName.toLowerCase(),
          selector: node.tagName.toLowerCase(),
        });
      }
    }

    const focusTarget =
      document.querySelector("a[href], button:not([disabled]), input, select, textarea") ||
      document.body;
    focusTarget.focus();
    const focusStyle = getComputedStyle(focusTarget);
    const outline = parse(focusStyle.outlineColor);
    if (outline && Number.parseFloat(focusStyle.outlineWidth) > 0) {
      const background = backgroundOf(focusTarget.parentElement || focusTarget);
      const painted = outline[3] < 1 ? mix(outline, background) : outline;
      const measured = ratio(painted, background);
      checked.focus += 1;
      if (measured + 0.01 < 3) {
        failures.push({
          kind: "focus",
          needed: 3,
          measured: Number(measured.toFixed(2)),
          text: "focus indicator",
          selector: focusTarget.tagName.toLowerCase(),
        });
      }
    }

    return { checked, failures };
  });
}

export async function resolveAxeContrast(page, incomplete) {
  const unresolved = [];
  for (const violation of incomplete) {
    if (violation.id !== "color-contrast") continue;
    for (const node of violation.nodes) {
      const selector = node.target && node.target[0];
      if (!selector) {
        unresolved.push({ id: violation.id, target: node.target, reason: "missing selector" });
        continue;
      }
      const measured = await page.evaluate((query) => {
        const element = document.querySelector(query);
        if (!element) return null;
        if (element.closest(":disabled, [disabled], [aria-disabled='true']")) {
          return { measured: 99, needed: 0 };
        }
        const parse = (value) => {
          const match = String(value).match(/rgba?\((\d+),\s*(\d+),\s*(\d+)(?:,\s*(\d*\.?\d+))?/i);
          if (!match) return null;
          return [
            Number(match[1]),
            Number(match[2]),
            Number(match[3]),
            match[4] === undefined ? 1 : Number(match[4]),
          ];
        };
        const channelOf = (value) => {
          const normalized = value / 255;
          return normalized <= 0.03928 ? normalized / 12.92 : ((normalized + 0.055) / 1.055) ** 2.4;
        };
        const lum = ([r, g, b]) =>
          0.2126 * channelOf(r) + 0.7152 * channelOf(g) + 0.0722 * channelOf(b);
        const mix = (front, back) => {
          const alpha = front[3];
          return [
            Math.round(front[0] * alpha + back[0] * (1 - alpha)),
            Math.round(front[1] * alpha + back[1] * (1 - alpha)),
            Math.round(front[2] * alpha + back[2] * (1 - alpha)),
            1,
          ];
        };
        let current = element;
        let stacked = [255, 255, 255, 1];
        const layers = [];
        while (current) {
          const color = parse(getComputedStyle(current).backgroundColor);
          if (color && color[3] > 0) layers.push(color);
          current = current.parentElement;
        }
        for (let index = layers.length - 1; index >= 0; index -= 1)
          stacked = mix(layers[index], stacked);
        const color = parse(getComputedStyle(element).color);
        if (!color) return null;
        const painted = color[3] < 1 ? mix(color, stacked) : color;
        const lighter = Math.max(lum(painted), lum(stacked));
        const darker = Math.min(lum(painted), lum(stacked));
        const style = getComputedStyle(element);
        const size = Number.parseFloat(style.fontSize);
        const weight = Number(style.fontWeight) || 400;
        const large = size >= 18 || (size >= 14 && weight >= 700);
        return {
          measured: (lighter + 0.05) / (darker + 0.05),
          needed: large ? 3 : 4.5,
        };
      }, selector);
      if (!measured || measured.measured + 0.01 < measured.needed) {
        unresolved.push({
          id: "color-contrast",
          target: node.target,
          measured,
        });
      }
    }
  }
  return unresolved;
}
