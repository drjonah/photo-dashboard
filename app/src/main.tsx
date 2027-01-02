import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import "./styles.css";

function showError(message: string) {
  const root = document.getElementById("root");
  if (root) {
    root.innerHTML = `<pre style="color:#f5a524;padding:24px;white-space:pre-wrap">${message}</pre>`;
  }
}

window.addEventListener("error", (event) => showError(String(event.error || event.message)));
window.addEventListener("unhandledrejection", (event) => showError(String(event.reason)));

try {
  ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
    <React.StrictMode>
      <App />
    </React.StrictMode>,
  );
} catch (error) {
  showError(String(error));
}
