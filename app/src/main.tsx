import { StrictMode, Component, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { say, watch } from "./store";
import "./styles.css";

/** A mistake in one page shouldn't take the window down. */
class Safe extends Component<{ children: ReactNode }, { why: string | null }> {
  state = { why: null };
  static getDerivedStateFromError = (e: unknown) => ({ why: String(e) });
  render() {
    if (this.state.why === null) return this.props.children;
    return (
      <div className="start" data-tauri-drag-region>
        <div className="empty">
          <h2>This page couldn't be shown</h2>
          <p>{this.state.why}</p>
          <button className="btn" onClick={() => ((location.hash = "#/library"), this.setState({ why: null }))}>Go to the library</button>
        </div>
      </div>
    );
  }
}

addEventListener("unhandledrejection", (e) => say(String(e.reason), "bad"));
addEventListener("contextmenu", (e) => !(e.target as HTMLElement).closest("input, .read") && e.preventDefault());
watch();
createRoot(document.getElementById("root")!).render(<StrictMode><Safe><App /></Safe></StrictMode>);
