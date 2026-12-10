// The "/" commands: the list shown as you type, and /help. main.js carries them out.
(() => {
  // name, argument hint, what it does, whether the argument is required, other spellings
  const COMMANDS = [
    { group: "Do something now", name: "open", args: "app or folder", about: "Open it", needs: true },
    { name: "volume", args: "0-100, up or down", about: "Set the volume", needs: true },
    { name: "brightness", args: "0-100", about: "Set screen brightness", needs: true },
    { name: "workspace", args: "1-10", about: "Switch workspace", needs: true },
    { name: "play", about: "Play music" },
    { name: "pause", about: "Pause music" },
    { name: "next", about: "Next song" },
    { name: "mute", about: "Mute the sound" },
    { name: "unmute", about: "Turn the sound back on" },
    { group: "Plan", name: "tasks", args: "new task", about: "Add a task, or show tasks", also: ["todo"] },
    { name: "remind", args: "stretch in 30 minutes", about: "Set a reminder", needs: true },
    { name: "timer", args: "minutes", about: "Start a timer", needs: true },
    { name: "focus", args: "minutes and task", about: "Start a focus block" },
    { name: "cron", about: "Show schedules" },
    { name: "capture", about: "Open quick capture" },
    { group: "Chat", name: "new", about: "Start a new chat", also: ["clear"] },
    { name: "undo", about: "Remove the last question and answer" },
    { name: "history", about: "Past chats", also: ["sessions"] },
    { name: "incognito", about: "Turn incognito on or off" },
    { name: "model", args: "name", about: "Switch model", also: ["switch", "load"] },
    { name: "models", about: "Install and manage models" },
    {
      group: "Memory and agents",
      name: "remember",
      args: "fact about you",
      about: "Save it to your profile",
      needs: true,
      also: ["profile"],
    },
    { name: "learn", args: "rule", about: "Save a rule to follow", needs: true, also: ["rule"] },
    { name: "mycontext", about: "See what is remembered", also: ["context"] },
    { name: "dispatch", args: "task", about: "Hand a task to a coding agent" },
    { name: "intake", args: "project name", about: "Start a new project" },
    { group: "Go to", name: "chat", about: "Chat" },
    { name: "terminal", about: "Terminal" },
    { name: "split", about: "Chat beside the terminal" },
    { name: "settings", about: "Settings" },
    { name: "discord", about: "Discord settings" },
    { name: "help", about: "List every command" },
  ];

  const input = document.getElementById("chat-input");
  const form = document.getElementById("chat-form");
  const menu = document.getElementById("slash-menu");
  let shown = [];
  let selected = 0;

  const usage = (c) => `/${c.name}${c.args ? ` <${c.args}>` : ""}`;

  window.slashCommands = {
    find: (name) => COMMANDS.find((c) => c.name === name || c.also?.includes(name)),
    usage,
    help: () =>
      COMMANDS.map((c) => `${c.group ? `\n**${c.group}**\n` : ""}- \`${usage(c)}\` ${c.about}`)
        .join("\n")
        .trim(),
  };

  function close() {
    menu.hidden = true;
    shown = [];
  }

  function draw() {
    menu.replaceChildren(
      ...shown.map((c, i) => {
        const row = document.createElement("button");
        row.type = "button";
        row.className = `slash-item${i === selected ? " selected" : ""}`;
        const name = document.createElement("span");
        name.className = "slash-name";
        name.textContent = usage(c);
        const about = document.createElement("span");
        about.className = "slash-about";
        about.textContent = c.about;
        row.append(name, about);
        // Keep the cursor in the message box.
        row.addEventListener("mousedown", (e) => e.preventDefault());
        row.addEventListener("click", () => pick(c, true));
        return row;
      }),
    );
    menu.hidden = false;
    menu.children[selected]?.scrollIntoView({ block: "nearest" });
  }

  /** Fills in the command; runs it too if asked and it needs nothing more. */
  function pick(command, run) {
    close();
    input.value = `/${command.name}${command.args ? " " : ""}`;
    input.focus();
    if (run && !command.needs) form.requestSubmit();
  }

  // Only while the command itself is being typed, not its argument.
  function update() {
    const typed = input.value.match(/^\/([a-z]*)$/i)?.[1].toLowerCase();
    if (typed === undefined) return close();
    shown = COMMANDS.filter((c) => c.name.startsWith(typed) || c.also?.some((a) => a.startsWith(typed)));
    // A fully typed command comes first, so Enter runs that one.
    shown.sort((a, b) => (b.name === typed) - (a.name === typed));
    selected = 0;
    if (shown.length) draw();
    else close();
  }

  input.addEventListener("input", update);
  input.addEventListener("focus", update);
  input.addEventListener("blur", close);
  input.addEventListener("keydown", (e) => {
    if (menu.hidden || e.isComposing) return;
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      selected = (selected + (e.key === "ArrowDown" ? 1 : shown.length - 1)) % shown.length;
      draw();
    } else if (e.key === "Tab" && !e.shiftKey) {
      pick(shown[selected], false);
    } else if (e.key === "Enter") {
      pick(shown[selected], true);
    } else if (e.key === "Escape") {
      close();
      e.stopPropagation();
    } else {
      return;
    }
    e.preventDefault();
  });
  form.addEventListener("submit", close);
})();
