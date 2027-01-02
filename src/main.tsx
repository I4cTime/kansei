import React, { type ReactNode } from "react";
import ReactDOM from "react-dom/client";
import "./index.css";
import { parsePopout } from "./canvas/popout";

const show = (node: ReactNode) => ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(<React.StrictMode>{node}</React.StrictMode>);

// A pop-out window loads its card only, and nothing of the app's modules.
const popout = parsePopout(window.location.search);
if (popout) {
  void Promise.all([import("./canvas/PopoutCard"), import("./canvas/popoutTheme").then((m) => m.followTheme())]).then(([{ PopoutCard }]) => show(<PopoutCard target={popout} />));
} else {
  void import("./app/App").then(({ default: App }) => show(<App />));
}
