import React from "react";
import ReactDOM from "react-dom/client";
import "./styles/index.css";

function TrayPlaceholder() {
  return <div className="p-4 text-sm">Antigravity View Tray</div>;
}

ReactDOM.createRoot(document.getElementById("tray-root")!).render(
  <React.StrictMode>
    <TrayPlaceholder />
  </React.StrictMode>,
);
