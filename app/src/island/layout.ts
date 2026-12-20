/** Measures the open island's natural content height off-screen, without the island's width/height transitions. Returns 0 where layout is unavailable (such as jsdom). */
export function openContentHeight(html: string, width: number): number {
  if (typeof document === "undefined" || !document.body) return 0;
  const host = document.createElement("div");
  host.className = "island";
  host.setAttribute("aria-hidden", "true");
  host.style.cssText = `position:fixed;left:-10000px;top:0;width:${width}px;height:auto;visibility:hidden;pointer-events:none;transition:none;animation:none;`;
  host.innerHTML = html;
  const panel = host.querySelector<HTMLElement>(".isl-panel");
  if (!panel) return 0;
  panel.style.cssText = "position:relative;inset:auto;height:auto;overflow:visible;flex:none";
  const body = panel.querySelector<HTMLElement>(".isl-body");
  if (body) body.style.cssText = "flex:none;overflow:visible;min-height:0";
  for (const item of panel.querySelectorAll<HTMLElement>(".isl-deck,.isl-grid,.isl-clips,.isl-perfs")) {
    item.style.flex = "none";
    item.style.minHeight = "0";
    item.style.overflow = "visible";
    item.style.height = "auto";
  }
  document.body.append(host);
  const measured = panel.getBoundingClientRect().height || panel.offsetHeight || host.offsetHeight || 0;
  host.remove();
  return measured;
}
