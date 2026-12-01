import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { Button, Dialog, Field, IconButton, inputClass, Notice, CloseIcon } from "./index";

describe("Button", () => {
  it("does not submit the form it is in by default", () => {
    const submit = vi.fn();
    render(
      <form onSubmit={(event) => { event.preventDefault(); submit(); }}>
        <Button>Save</Button>
      </form>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(submit).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Save" }).getAttribute("type")).toBe("button");
  });

  it("submits the form when it is asked to be a submit button", () => {
    const submit = vi.fn();
    render(
      <form onSubmit={(event) => { event.preventDefault(); submit(); }}>
        <Button type="submit">Save</Button>
      </form>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(submit).toHaveBeenCalledOnce();
  });
});

describe("IconButton", () => {
  it("has the label as its accessible name", () => {
    render(
      <IconButton label="Close">
        <CloseIcon />
      </IconButton>,
    );
    expect(screen.getByRole("button", { name: "Close" }).getAttribute("title")).toBe("Close");
  });
});

describe("icons", () => {
  it("hide themselves from a screen reader", () => {
    const { container } = render(<CloseIcon />);
    expect(container.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
  });
});

describe("Field", () => {
  it("ties the label to the control", () => {
    render(
      <Field label="Name">
        {(props) => <input {...props} className={inputClass} />}
      </Field>,
    );
    expect(screen.getByLabelText("Name").tagName).toBe("INPUT");
  });

  it("describes the control by its hint and error, and marks it invalid", () => {
    render(
      <Field label="Name" hint="Your full name" error="Required">
        {(props) => <input {...props} />}
      </Field>,
    );
    const input = screen.getByLabelText("Name");
    const described = (input.getAttribute("aria-describedby") ?? "").split(" ");
    expect(described).toHaveLength(2);
    expect(document.getElementById(described[0] ?? "")?.textContent).toBe("Your full name");
    expect(document.getElementById(described[1] ?? "")?.textContent).toBe("Required");
    expect(input.getAttribute("aria-invalid")).toBe("true");
  });

  it("leaves the control without a description or invalid mark when there is no error", () => {
    render(
      <Field label="Name">
        {(props) => <input {...props} />}
      </Field>,
    );
    const input = screen.getByLabelText("Name");
    expect(input.hasAttribute("aria-describedby")).toBe(false);
    expect(input.hasAttribute("aria-invalid")).toBe(false);
  });
});

describe("Dialog", () => {
  it("opens as a modal dialog with its title as its name", () => {
    render(
      <Dialog title="Rename" onClose={() => {}}>
        <p>Body</p>
      </Dialog>,
    );
    const dialog = screen.getByRole("dialog", { name: "Rename" });
    expect(dialog.hasAttribute("open")).toBe(true);
  });

  it("calls onClose when the dialog is cancelled", () => {
    const onClose = vi.fn();
    render(
      <Dialog title="Rename" onClose={onClose}>
        <p>Body</p>
      </Dialog>,
    );
    const cancel = new Event("cancel", { cancelable: true });
    screen.getByRole("dialog", { name: "Rename" }).dispatchEvent(cancel);
    expect(onClose).toHaveBeenCalledOnce();
    expect(cancel.defaultPrevented).toBe(true);
  });

  it("returns focus to the element that opened it when it unmounts", () => {
    function Host() {
      const [open, setOpen] = useState(false);
      return (
        <>
          <Button onClick={() => setOpen(true)}>Open</Button>
          {open ? (
            <Dialog title="Rename" onClose={() => setOpen(false)}>
              <p>Body</p>
            </Dialog>
          ) : null}
        </>
      );
    }
    render(<Host />);
    const opener = screen.getByRole("button", { name: "Open" });
    opener.focus();
    fireEvent.click(opener);
    expect(screen.getByRole("dialog", { name: "Rename" })).toBeTruthy();
    fireEvent(screen.getByRole("dialog", { name: "Rename" }), new Event("cancel", { cancelable: true }));
    expect(screen.queryByRole("dialog", { name: "Rename" })).toBeNull();
    expect(document.activeElement).toBe(opener);
  });
});

describe("Notice", () => {
  it("renders with its role even when it has no text", () => {
    const role = "status" as const;
    render(<Notice role={role} />);
    expect(screen.getByRole("status").textContent).toBe("");
  });

  it("shows its text in the warning tone", () => {
    render(
      <Notice tone="warn" role="note">
        Careful
      </Notice>,
    );
    const note = screen.getByRole("note");
    expect(note.textContent).toBe("Careful");
    expect(note.className).toContain("bg-warn");
  });
});

describe("IconButton type", () => {
  it("does not submit the form it is in by default", () => {
    const submit = vi.fn();
    render(
      <form onSubmit={(event) => { event.preventDefault(); submit(); }}>
        <IconButton label="Close"><CloseIcon /></IconButton>
      </form>,
    );
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(submit).not.toHaveBeenCalled();
  });
});
