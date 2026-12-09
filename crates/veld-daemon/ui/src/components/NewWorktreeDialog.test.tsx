import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { OutfitState, PaneSpec, Worktree } from "../api";
import { render } from "../shared/testRender";
import { NewWorktreeDialog, type NewWorktreeFields } from "./dialogs";

/**
 * The New worktree dialog's prompt attachments, rendered.
 *
 * `ide/promptAttachments.test.ts` pins what is kept and what is refused. What it
 * cannot reach is the wiring, which is all JSX and event handlers: that the
 * *panel* takes a drop, that a pasted screenshot becomes a row instead of
 * nothing, that the picker adds, that a row's ✕ takes it back, and that files
 * alone are enough to launch the agent — each one an `onX` a refactor can drop
 * without failing anything typed.
 */

// The dialog fetches its branch list and marker choices on mount. Branches
// resolve (empty) because Create stays disabled until they have; the marker
// lists never do, which leaves the daemon's own assignment in charge — a state
// the dialog already handles.
// What outfit answers for the repo. Off by default: most people do not have it,
// and the dialog must look the same for them as before.
const outfit = vi.hoisted(() => ({ state: { status: "off", required: false, profiles: [] } as OutfitState }));

vi.mock("../api", async (importOriginal) => {
  const real = await importOriginal<typeof import("../api")>();
  return {
    ...real,
    api: {
      repoBranches: () =>
        Promise.resolve({
          local: [],
          remote: [{ name: "origin/trunk", refname: "refs/remotes/origin/trunk", local_name: "trunk", has_local: false }],
          default_branch: "trunk",
        }),
      outfitState: () => Promise.resolve(outfit.state),
      worktreeEmoji: () => new Promise(() => {}),
      worktreeColors: () => new Promise(() => {}),
    },
  };
});

const claude = {
  id: "claude",
  label: "Claude",
  kind: "terminal",
  available: true,
  can_resume: false,
  has_sessions: false,
  agent: true,
  auto_resume: false,
  close_on_exit: false,
  fixed_label: true,
} as PaneSpec;

type Body = Parameters<Parameters<typeof NewWorktreeDialog>[0]["onCreate"]>[0];

function open(
  pathOf: (file: File) => string | null = () => null,
  extra: {
    sources?: Worktree[];
    spinOffFrom?: Worktree;
    restore?: { fields: NewWorktreeFields; error: string };
    promptDraft?: string;
  } = {},
) {
  const onCreate = vi.fn<(body: Body, fields: NewWorktreeFields) => void>();
  render(
    <NewWorktreeDialog
      onCreate={onCreate}
      restore={extra.restore}
      repoRoot="/repo"
      sources={extra.sources ?? []}
      spinOffFrom={extra.spinOffFrom}
      takenAliases={[]}
      agents={[claude]}
      newMode="prompt"
      onNewModeChange={() => {}}
      rememberedAgent=""
      promptDraft={extra.promptDraft ?? ""}
      onPromptDraft={() => {}}
      onAgentPicked={() => {}}
      pathOf={pathOf}
      lane=""
      usedBy={{}}
      colorUsedBy={{}}
      markerStyle="emoji"
      onStyleChange={() => {}}
      createFrom="origin"
      onClose={() => {}}
    />,
  );
  return { onCreate };
}

/** The panel — exactly one element, which is what styling it by attribute buys. */
const surface = () => {
  expect(document.querySelectorAll("[data-drop-surface]")).toHaveLength(1);
  const el = document.querySelector("[data-drop-surface]");
  if (!el) throw new Error("the dialog panel is not rendered");
  return el;
};

const png = (name = "shot.png") => new File([new Uint8Array([1, 2, 3])], name, { type: "image/png" });
const json = () => new File(['{"a":1}'], "data.json", { type: "application/json" });

/** The `DataTransfer` a file drag carries, as far as the handlers read it. */
const fileDrag = (files: File[]) => ({ dataTransfer: { types: ["Files"], files, dropEffect: "none" } });

beforeEach(() => {
  // jsdom has no layout, so no `scrollIntoView`; an open combobox calls it.
  Element.prototype.scrollIntoView = vi.fn();
  // jsdom has no object URLs; the thumbnail only needs *a* URL to render.
  URL.createObjectURL = vi.fn(() => "blob:test");
  URL.revokeObjectURL = vi.fn();
});

afterEach(() => {
  vi.restoreAllMocks();
  outfit.state = { status: "off", required: false, profiles: [] };
});

test("this file runs in the `dom` project, with a DOM", () => {
  expect(typeof document).toBe("object");
});

describe("NewWorktreeDialog attachments", () => {
  test("a drop anywhere on the panel attaches, with the veil shown while dragging", () => {
    open((f) => `/Users/me/${f.name}`);
    // The header is part of the panel, so it is as good a target as the field.
    const title = screen.getByText("New worktree");
    fireEvent.dragEnter(title, fileDrag([]));
    expect(screen.getByText("Drop to attach to the prompt")).toBeTruthy();
    fireEvent.drop(title, fileDrag([png(), json()]));
    expect(screen.queryByText("Drop to attach to the prompt")).toBeNull();

    expect(screen.getByText("shot.png")).toBeTruthy();
    expect(screen.getByText("data.json")).toBeTruthy();
    // The image is shown as itself, the JSON as its name.
    expect(surface().querySelectorAll("img.prompt-attachment-thumb")).toHaveLength(1);
    expect(surface().querySelectorAll(".prompt-attachment.is-image")).toHaveLength(1);
  });

  test("the veil survives the drag crossing from one child to the next", () => {
    open();
    const field = screen.getByRole("textbox", { name: "Prompt" });
    const title = screen.getByText("New worktree");
    // Enter the next child before leaving the last, the order browsers use.
    fireEvent.dragEnter(title, fileDrag([]));
    fireEvent.dragEnter(field, fileDrag([]));
    fireEvent.dragLeave(title, fileDrag([]));
    expect(screen.getByText("Drop to attach to the prompt")).toBeTruthy();
    fireEvent.dragLeave(field, fileDrag([]));
    expect(screen.queryByText("Drop to attach to the prompt")).toBeNull();
  });

  test("a drag that is not files is left alone", () => {
    open();
    const event = fireEvent.dragOver(surface(), { dataTransfer: { types: ["text/plain"], files: [] } });
    // `true` means nothing called `preventDefault`: the window guard decides.
    expect(event).toBe(true);
    expect(screen.queryByText("Drop to attach to the prompt")).toBeNull();
  });

  test("every tile shows its size; a browser tab says once that paths are hidden", () => {
    open();
    fireEvent.drop(surface(), fileDrag([json(), png()]));
    // A file leads with its name and size; an image is the picture, with its
    // type and size on the chip and its name kept for a screen reader.
    expect(screen.getByText("7 B")).toBeTruthy();
    expect(screen.getByText("JSON")).toBeTruthy();
    expect(screen.getByText("PNG · 3 B")).toBeTruthy();
    expect(screen.getByText("shot.png")).toBeTruthy();
    expect(
      screen.getAllByText("This browser tab can't see where files live, so the agent gets a copy of each."),
    ).toHaveLength(1);
  });

  test("a desktop file's path is on its tile's tooltip, and there is no browser note", () => {
    open((f) => `/Users/me/${f.name}`);
    fireEvent.drop(surface(), fileDrag([json()]));
    const tile = screen.getByText("data.json").closest("li");
    expect(tile?.getAttribute("title")).toBe("data.json\n7 B\n/Users/me/data.json");
    expect(screen.queryByText(/This browser tab can't see/)).toBeNull();
  });

  // A macOS screenshot dragged from its corner thumbnail lives in a temporary
  // folder that is gone by the time the agent reads it — the agent then gets
  // the path as plain text. So its bytes are read at drop time and uploaded.
  test("a temporary file is copied at drop time and travels without its path", async () => {
    const temp = "/var/folders/x1/abc/T/TemporaryItems/NSIRD_screencaptureui_A/Bildschirmfoto.png";
    const { onCreate } = open(() => temp);
    fireEvent.drop(surface(), fileDrag([png("Bildschirmfoto.png")]));
    await waitFor(() =>
      expect(screen.getByText("Bildschirmfoto.png").closest("li")?.getAttribute("title")).toBe(
        `Bildschirmfoto.png\n3 B\nCopied from a temporary file: ${temp}`,
      ),
    );
    expect(screen.queryByText(/This browser tab can't see/)).toBeNull();

    const create = screen.getByRole("button", { name: "Create worktree" });
    await waitFor(() => expect((create as HTMLButtonElement).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(create);
    });
    const body = onCreate.mock.calls[0][0];
    expect(body.attachments?.map((a) => [a.file.name, a.file.size, a.path])).toEqual([
      ["Bildschirmfoto.png", 3, null],
    ]);
  });

  test("a pasted screenshot becomes an attachment, a pasted sentence does not", () => {
    open();
    const field = screen.getByRole("textbox", { name: "Prompt" });
    const shot = new File([new Uint8Array([1])], "", { type: "image/png" });
    fireEvent.paste(field, {
      clipboardData: { items: [{ kind: "file", type: "image/png", getAsFile: () => shot }] },
    });
    // Unnamed clipboard bytes are named by their type.
    expect(screen.getByText("pasted-image.png")).toBeTruthy();

    fireEvent.paste(field, {
      clipboardData: {
        items: [
          { kind: "string", type: "text/plain", getAsFile: () => null },
          { kind: "file", type: "image/png", getAsFile: () => png("other.png") },
        ],
      },
    });
    expect(screen.queryByText("other.png")).toBeNull();
  });

  test("Add files picks files, and a row's remove button takes one back", () => {
    open();
    const input = document.querySelector<HTMLInputElement>('input[type="file"]');
    if (!input) throw new Error("no file input behind Add files");
    expect(input.multiple).toBe(true);
    Object.defineProperty(input, "files", { value: [png(), json()], configurable: true });
    fireEvent.change(input);
    expect(screen.getByText("shot.png")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Remove shot.png" }));
    expect(screen.queryByText("shot.png")).toBeNull();
    expect(screen.getByText("data.json")).toBeTruthy();
  });

  test("the files sit inside the prompt's box", () => {
    open((f) => `/Users/me/${f.name}`);
    fireEvent.drop(surface(), fileDrag([png()]));
    const box = screen.getByRole("textbox", { name: "Prompt" }).closest(".prompt-composer");
    expect(box?.querySelector('ul[aria-label="Attached files"]')).toBeTruthy();
  });

  // jsdom lays nothing out, so the row's geometry is stubbed: eleven 112px tiles
  // 8px apart after 10px of padding, in a 500px row — what the dialog shows.
  test("one row scrolls, and a fade says how many files are past its end until none are", () => {
    const row = (el: HTMLElement) => el.matches('ul[aria-label="Attached files"]');
    const index = (el: HTMLElement) => Array.prototype.indexOf.call(el.parentElement?.children ?? [], el);
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
      return row(this) ? 500 : 0;
    });
    // jsdom ignores a written `scrollLeft`, so the row's scroll position is this.
    let scrolled = 0;
    vi.spyOn(HTMLElement.prototype, "scrollLeft", "get").mockImplementation(function (this: HTMLElement) {
      return row(this) ? scrolled : 0;
    });
    vi.spyOn(HTMLElement.prototype, "offsetLeft", "get").mockImplementation(function (this: HTMLElement) {
      return this.matches("li.prompt-attachment") ? 10 + index(this) * 120 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (this: HTMLElement) {
      return this.matches("li.prompt-attachment") ? 112 : 0;
    });
    open((f) => `/Users/me/${f.name}`);
    fireEvent.drop(
      surface(),
      fileDrag(Array.from({ length: 11 }, (_, i) => new File(["x"], `f${i}.json`, { type: "application/json" }))),
    );
    // Tiles 4 to 10 are cut or past the end.
    expect(screen.getByText("7 more files")).toBeTruthy();

    const list = document.querySelector<HTMLElement>('ul[aria-label="Attached files"]');
    if (!list) throw new Error("no attachment row");
    scrolled = 821; // the last tile still 1px short
    fireEvent.scroll(list);
    expect(screen.getByText("1 more file")).toBeTruthy();
    scrolled = 832; // the end of the row: 1322 + 10 - 500
    fireEvent.scroll(list);
    expect(screen.queryByText(/more files?$/)).toBeNull();
  });

  test("an empty browser file is refused out loud", () => {
    open();
    fireEvent.drop(surface(), fileDrag([new File([], "folder")]));
    expect(
      screen.getByText("folder is empty or a folder — a browser tab can only attach files with content"),
    ).toBeTruthy();
  });

  test("files alone launch the agent, and travel with the create", async () => {
    const { onCreate } = open((f) => `/Users/me/${f.name}`);
    fireEvent.drop(surface(), fileDrag([png()]));
    expect(
      screen.getByText(/Opens Claude with the files\./),
    ).toBeTruthy();

    const create = screen.getByRole("button", { name: "Create worktree" });
    await waitFor(() => expect((create as HTMLButtonElement).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(create);
    });
    expect(onCreate).toHaveBeenCalledTimes(1);
    const body = onCreate.mock.calls[0][0];
    expect(body.agent).toBe("claude");
    expect(body.prompt).toBe("");
    expect(body.attachments?.map((a) => [a.file.name, a.path])).toEqual([
      ["shot.png", "/Users/me/shot.png"],
    ]);
  });

  test("with neither text nor files, nothing is launched", async () => {
    const { onCreate } = open();
    const create = screen.getByRole("button", { name: "Create worktree" });
    await waitFor(() => expect((create as HTMLButtonElement).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(create);
    });
    const body = onCreate.mock.calls[0][0];
    expect(body.agent).toBeUndefined();
    expect(body.attachments).toBeUndefined();
  });
});

describe("NewWorktreeDialog base branch", () => {
  /** The picker's visible input — Mantine also labels its listbox. */
  const startsFrom = () =>
    screen
      .getAllByLabelText("Starts from")
      .find((el): el is HTMLInputElement => el instanceof HTMLInputElement && el.type !== "hidden") ??
    (() => {
      throw new Error("no Starts from field");
    })();
  // The main checkout sits on a feature branch, which must not become the default.
  const main = { id: 1, path: "/repo", branch: "feat/wip", alias: "repo", is_main: true } as Worktree;
  const feat = { id: 2, path: "/wt/feat", branch: "feat/x", alias: "feat", is_main: false } as Worktree;

  test("says where a default create starts, naming the repo's own default branch", async () => {
    open(undefined, { sources: [main, feat] });
    const field = startsFrom();
    await waitFor(() => expect(field.value).toBe("origin/trunk"));
    expect(screen.getByText("fetched first when online.")).toBeTruthy();
  });

  test("a spin-off is flagged, and the default is one pick away", async () => {
    const { onCreate } = open(undefined, { sources: [main, feat], spinOffFrom: feat });
    const field = startsFrom();
    expect(field.value).toBe("feat/x");
    expect(await screen.findByText(/^plus its uncommitted changes\./)).toBeTruthy();

    // Searched for, the way a picker of every branch is used.
    fireEvent.click(field);
    fireEvent.change(field, { target: { value: "trunk" } });
    // Queried by attribute rather than role: the dropdown is still in its
    // opening transition, which keeps it out of the accessibility tree.
    const option = await waitFor(() => {
      const found = [...document.querySelectorAll("[data-combobox-option]")].find(
        (o) => o.textContent === "origin/trunk",
      );
      if (!found) throw new Error("the default is not offered");
      return found;
    });
    fireEvent.click(option);
    expect(field.value).toBe("origin/trunk");
    expect(screen.queryByText(/uncommitted changes/)).toBeNull();

    const create = screen.getByRole("button", { name: "Create worktree" });
    await waitFor(() => expect((create as HTMLButtonElement).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(create);
    });
    expect(onCreate.mock.calls[0][0].source).toEqual({ kind: "new_branch" });
  });

  test("a spin-off replaced by a misclick can be picked back", async () => {
    const { onCreate } = open(undefined, { sources: [main, feat], spinOffFrom: feat });
    const field = startsFrom();
    const pick = async (search: string, label: string) => {
      fireEvent.click(field);
      fireEvent.change(field, { target: { value: search } });
      const option = await waitFor(() => {
        const found = [...document.querySelectorAll("[data-combobox-option]")].find(
          (o) => o.textContent === label,
        );
        if (!found) throw new Error(`${label} is not offered`);
        return found;
      });
      fireEvent.click(option);
    };
    await pick("trunk", "origin/trunk");
    expect(field.value).toBe("origin/trunk");
    await pick("feat", "feat/x");
    expect(field.value).toBe("feat/x");

    const create = screen.getByRole("button", { name: "Create worktree" });
    await waitFor(() => expect((create as HTMLButtonElement).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(create);
    });
    expect(onCreate.mock.calls[0][0].source).toEqual({
      kind: "worktree",
      from_path: "/wt/feat",
      carry_over: true,
    });
  });
});

describe("NewWorktreeDialog outfit", () => {
  const ready = (over: Partial<OutfitState> = {}): OutfitState => ({
    status: "ready",
    required: false,
    current: { name: "team", pinned: false },
    profiles: [
      { name: "team", tier: "builtin", files: [] },
      { name: "peter", tier: "local", files: ["AGENTS.md"] },
    ],
    ...over,
  });

  test("renders nothing, and sends nothing, unless outfit is ready", async () => {
    const { onCreate } = open();
    const create = screen.getByRole("button", { name: "Create worktree" });
    await waitFor(() => expect((create as HTMLButtonElement).disabled).toBe(false));
    expect(screen.queryByRole("combobox", { name: "Outfit" })).toBeNull();
    await act(async () => {
      fireEvent.click(create);
    });
    expect("outfit" in onCreate.mock.calls[0][0] && onCreate.mock.calls[0][0].outfit !== undefined).toBe(false);
  });

  test("preselects the repo default and sends it with the create", async () => {
    outfit.state = ready({ default: "peter" });
    const { onCreate } = open();
    const select = await screen.findByRole("combobox", { name: "Outfit" });
    expect((select as HTMLInputElement).value).toBe("peter");
    const create = screen.getByRole("button", { name: "Create worktree" });
    await waitFor(() => expect((create as HTMLButtonElement).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(create);
    });
    expect(onCreate.mock.calls[0][0].outfit).toBe("peter");
  });

  test("offers profiles by name, never by the files they swap", async () => {
    outfit.state = ready();
    open();
    fireEvent.click(await screen.findByRole("combobox", { name: "Outfit" }));
    expect(await screen.findByRole("option", { name: "peter", hidden: true })).toBeTruthy();
    expect(screen.queryByText(/AGENTS\.md/)).toBeNull();
  });
});

/**
 * The dialog closes on the click and the create finishes behind it
 * (`ide/creatingWorktrees.ts`), so a refusal arrives after the dialog is gone.
 * What brings it back is the fields handed over with the create — pinned here,
 * because losing one of them is silent: the dialog just reopens a little
 * emptier than it closed.
 */
describe("NewWorktreeDialog background create", () => {
  test("the click hands over what the dialog holds, files included", async () => {
    const { onCreate } = open((f) => `/Users/me/${f.name}`);
    fireEvent.change(screen.getByRole("textbox", { name: "Prompt" }), {
      target: { value: "Fix the login loop" },
    });
    fireEvent.drop(surface(), fileDrag([png()]));
    const create = screen.getByRole("button", { name: "Create worktree" });
    await waitFor(() => expect((create as HTMLButtonElement).disabled).toBe(false));
    await act(async () => {
      fireEvent.click(create);
    });
    expect(onCreate).toHaveBeenCalledTimes(1);
    const fields = onCreate.mock.calls[0][1];
    expect(fields.prompt).toBe("Fix the login loop");
    expect(fields.attachments.map((a) => a.name)).toEqual(["shot.png"]);
    expect(fields.chosenMode).toBe("prompt");
  });

  test("a failed create reopens on its answers, with the refusal", async () => {
    const shot = png();
    open(undefined, {
      // A different draft in storage: the restored prompt must win over it.
      promptDraft: "something else",
      restore: {
        error: "a branch named 'fix-login' already exists",
        fields: {
          name: "Fix login",
          prompt: "Fix the login loop",
          attachments: [
            { id: "a0", name: "shot.png", path: "/Users/me/shot.png", copiedFrom: null, file: shot, image: true },
          ],
          agent: "claude",
          chosenMode: "prompt",
          mode: "new_branch",
          localBranch: "",
          remoteRef: "",
          startPoint: "",
          fromPath: "",
          carryOver: true,
          branchEdit: null,
          marker: { emoji: "🦊", color: "" },
          outfitPick: null,
        },
      },
    });
    expect(screen.getByText("a branch named 'fix-login' already exists")).toBeTruthy();
    expect(
      (screen.getByRole("textbox", { name: "Prompt" }) as HTMLTextAreaElement).value,
    ).toBe("Fix the login loop");
    // Prompt mode shows the name as the summary line, not as a field.
    expect(screen.getByText(/Named 'Fix login'\./)).toBeTruthy();
    expect(screen.getByText("shot.png")).toBeTruthy();
    // The prompt is the one just sent, not one kept from an earlier session.
    expect(screen.queryByText(/Prompt kept from last time/)).toBeNull();
  });
});
