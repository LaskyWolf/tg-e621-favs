import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import Root from "./Root";
import "./styles.css";

document.documentElement.dataset.platform = /windows/i.test(navigator.userAgent) ? "windows" : "linux";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Root />
  </StrictMode>,
);
