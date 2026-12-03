const list = document.getElementById("tabs");
const status = document.getElementById("status");

function say(text) {
  status.textContent = text;
}

function row(tab) {
  const item = document.createElement("li");
  item.className = tab.hidden ? "hidden" : "";
  const title = document.createElement("span");
  title.className = "title";
  title.textContent = tab.title || tab.url || `Tab ${tab.id}`;
  const badge = document.createElement("span");
  badge.className = "badge";
  badge.textContent = tab.active ? "active" : tab.pinned ? "pinned" : tab.hidden ? "hidden" : "";
  const toggle = document.createElement("button");
  toggle.textContent = tab.hidden ? "Show" : "Hide";
  toggle.addEventListener("click", async () => {
    if (tab.hidden) {
      await chrome.tabs.show(tab.id);
      say(`Shown: tab ${tab.id}`);
    } else {
      const hidden = await chrome.tabs.hide(tab.id);
      say(hidden.length ? `Hidden: tab ${tab.id}` : `Tab ${tab.id} can't be hidden (active, pinned, on screen or sharing)`);
    }
  });
  item.append(title, badge, toggle);
  return item;
}

async function render() {
  const tabs = await chrome.tabs.query({ currentWindow: true });
  list.replaceChildren(...tabs.map(row));
  const hidden = await chrome.tabs.query({ currentWindow: true, hidden: true });
  if (!status.textContent) say(`${tabs.length} tabs, ${hidden.length} hidden`);
}

document.getElementById("hide-others").addEventListener("click", async () => {
  const others = await chrome.tabs.query({ currentWindow: true, active: false, hidden: false });
  const hidden = await chrome.tabs.hide(others.map((tab) => tab.id));
  say(`Hid ${hidden.length} of ${others.length} tabs`);
});

document.getElementById("show-all").addEventListener("click", async () => {
  const hidden = await chrome.tabs.query({ hidden: true });
  await chrome.tabs.show(hidden.map((tab) => tab.id));
  say(`Showed ${hidden.length} tabs`);
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
  if ("hidden" in changeInfo) render();
});

render();
