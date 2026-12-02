// The only script on the page: the copy button beside the commands.

const buttons = document.querySelectorAll("[data-copy]");

for (const button of buttons) {
  const source = document.querySelector(button.dataset.copy);
  if (!source) continue;

  button.addEventListener("click", async () => {
    // Comments are there for the person reading; they are not typed.
    const text = source.innerText
      .split("\n")
      .filter((line) => !line.trimStart().startsWith("#"))
      .join("\n")
      .trim();

    try {
      await navigator.clipboard.writeText(text);
      const was = button.textContent;
      button.textContent = "Copied";
      setTimeout(() => {
        button.textContent = was;
      }, 1600);
    } catch {
      button.textContent = "Press ⌘C";
    }
  });
}
