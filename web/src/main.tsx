import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import Root from "./Root";
import { fetchDesktopColors } from "./api";
import "./styles.css";

const root = document.documentElement;
root.dataset.platform = /windows/i.test(navigator.userAgent) ? "windows" : "linux";
if (root.dataset.platform === "linux") {
  fetchDesktopColors().then(
    (colors) => Object.entries(colors).forEach(([name, value]) => root.style.setProperty(name, value)),
    (problem: unknown) => console.warn("Desktop colors not loaded, using the default look:", problem),
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
