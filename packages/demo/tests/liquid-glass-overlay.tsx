import { createRoot } from "react-dom/client";
import { LiquidGlassLayer } from "../src/shims/web/liquidGlass";
import { MenuHost, showMenu } from "../src/shims/web/menus";
import "../src/styles.css";

const ROWS = ["First row", "Second row", "Third row", "Fourth row"].map((title, i) => ({ id: `row-${i}`, title }));

document.body.style.cssText = "margin:0;width:100vw;height:100vh;background:linear-gradient(90deg,#d04848,#4868d0);font:14px system-ui";
const sheet = document.createElement("style");
sheet.textContent = "#fade{position:absolute;left:420px;top:320px;width:120px;height:40px;border:0;background:#eee;transition:background-color 120ms}#fade:hover{background:#333}";
document.head.appendChild(sheet);

function Page() {
  return (
    <>
      <div
        id="stage"
        style={{ position: "absolute", inset: 0 }}
        onContextMenu={(e) => {
          e.preventDefault();
          void showMenu(ROWS);
        }}
      />
      <div id="field" style={{ position: "absolute", left: 40, top: 80, width: 240, height: 36, borderRadius: 10, pointerEvents: "none" }}>
        <LiquidGlassLayer theme="light" glassStyle="clear" cornerRadius={10} radius={10} enabled fallback={null} />
      </div>
      <button id="fade">Fade</button>
      <MenuHost />
    </>
  );
}

createRoot(document.getElementById("root")!).render(<Page />);
