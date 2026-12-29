// The same line icons as the app has: crates/ui/src/icons.rs.

const ICONS = {
  mic: '<rect x="7.7" y="3.5" width="4.6" height="8" rx="2.3"/><path d="M5 9.5A5 5 0 0 0 15 9.5M10 14.5V16.5"/>',
  "mic-off":
    '<path d="M7.7 7.7V9.2A2.3 2.3 0 0 0 11.2 11.2M12.3 9V5.8A2.3 2.3 0 0 0 7.9 4.9M5 9.5A5 5 0 0 0 12.8 13.6M14.6 11.4A5 5 0 0 0 15 9.5M10 14.5V16.5M4 4L16 16"/>',
  camera: '<rect x="3.5" y="6" width="9" height="8" rx="1.8"/><path d="M12.5 9L16.5 6.8V13.2L12.5 11"/>',
  "camera-off":
    '<path d="M9 6H10.7A1.8 1.8 0 0 1 12.5 7.8V9L16.5 6.8V13.2L14 11.8M12.4 12.6A1.8 1.8 0 0 1 10.7 14H5.3A1.8 1.8 0 0 1 3.5 12.2V7.8A1.8 1.8 0 0 1 5.3 6M4 4L16 16"/>',
  screen: '<rect x="3.5" y="4.5" width="13" height="8.8" rx="1.5"/><path d="M7.5 16H12.5M10 11V7.2M8.2 8.8L10 7L11.8 8.8"/>',
  "hang-up":
    '<path d="M3.5 11.6C3.5 8.9 6.4 7.2 10 7.2C13.6 7.2 16.5 8.9 16.5 11.6V12.4C16.5 12.9 16 13.2 15.6 13.1L13.2 12.5C12.9 12.4 12.6 12.1 12.6 11.7V10.3C11 9.8 9 9.8 7.4 10.3V11.7C7.4 12.1 7.1 12.4 6.8 12.5L4.4 13.1C4 13.2 3.5 12.9 3.5 12.4V11.6Z"/>',
  lock: '<rect x="5" y="9" width="10" height="7" rx="1.6"/><path d="M7 9V6.8A3 3 0 0 1 13 6.8V9"/>',
} as const;

export type Icon = keyof typeof ICONS;

export function icon(name: Icon): SVGSVGElement {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 20 20");
  svg.setAttribute("aria-hidden", "true");
  // Only the lines above ever come here, never something somebody wrote.
  svg.innerHTML = ICONS[name];
  return svg;
}
