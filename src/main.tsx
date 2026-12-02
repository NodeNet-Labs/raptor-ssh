import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./styles.css";

// macOS draws the traffic lights over our top bar (titleBarStyle: Overlay);
// elsewhere the native title bar is kept and already shows the app name.
document.documentElement.classList.toggle("macos", navigator.userAgent.includes("Mac"));

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
