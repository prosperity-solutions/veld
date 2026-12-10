import { describe, expect, it } from "vitest";

import type { CreatingWorktree } from "./creatingWorktrees";
import {
  agentStartMessage,
  launchClearsDraft,
  clearsDraft,
  createSteps,
  creatingIn,
  draftForNewDialog,
  laterPhase,
  elapsedLabel,
  hideCreating,
  newProgressKey,
  originPhrase,
  stepState,
  stepsShown,
  takenWhileCreating,
} from "./creatingWorktrees";

const creating = (over: Partial<CreatingWorktree> = {}): CreatingWorktree => ({
  key: "c1",
  repoRoot: "/repo",
  lane: "",
  branch: "fix-login",
  alias: "fix-login",
  label: "Fix login",
  emoji: "",
  markerColor: "",
  prompt: "",
  existingIds: new Set<number>(),
  progressKey: "k1",
  startedAt: 0,
  steps: ["checking", "checking_out"],
  origin: "",
  agentLabel: null,
  attachmentNames: [],
  ...over,
});

const row = (id: number, branch: string, repoRoot = "/repo") => ({ id, branch, repo_root: repoRoot });

describe("hideCreating", () => {
  it("holds back the checkout a create is still making", () => {
    const rows = [row(1, "main"), row(2, "fix-login")];
    expect(hideCreating(rows, [creating()]).map((w) => w.id)).toEqual([1]);
  });

  it("never hides a row that was already listed at the click", () => {
    // A create from an existing local branch that `main` holds: git refuses it,
    // and `main` must not blink out of the rail while it does.
    const rows = [row(1, "main")];
    const c = creating({ branch: "main", existingIds: new Set([1]) });
    expect(hideCreating(rows, [c])).toEqual(rows);
  });

  it("only the create's own project", () => {
    const rows = [row(1, "fix-login", "/other")];
    expect(hideCreating(rows, [creating()])).toEqual(rows);
  });

  it("returns the same list when nothing is in flight", () => {
    const rows = [row(1, "main")];
    expect(hideCreating(rows, [])).toBe(rows);
  });
});

describe("creatingIn", () => {
  it("lists one section's creates, newest first", () => {
    const list = [
      creating({ key: "a", lane: "x" }),
      creating({ key: "b", lane: "" }),
      creating({ key: "c", lane: "x" }),
    ];
    expect(creatingIn(list, "x").map((c) => c.key)).toEqual(["c", "a"]);
  });
});

describe("takenWhileCreating", () => {
  it("adds the aliases in flight for the same project", () => {
    const list = [creating({ alias: "a" }), creating({ alias: "b", repoRoot: "/other" })];
    expect(takenWhileCreating(["main"], list, "/repo")).toEqual(["main", "a"]);
  });
});

describe("draftForNewDialog", () => {
  it("does not offer a prompt that is already on its way", () => {
    expect(draftForNewDialog("do it", [creating({ prompt: "do it" })], "/repo")).toBe("");
    expect(draftForNewDialog("do it\n", [creating({ prompt: "do it" })], "/repo")).toBe("");
  });

  it("does not offer a prompt whose worktree is made and whose agent waits to be opened", () => {
    const waiting = new Map([[7, { repoRoot: "/repo", prompt: "do it" }]]);
    expect(draftForNewDialog("do it", waiting.values(), "/repo")).toBe("");
  });

  it("keeps a draft that is not in flight", () => {
    expect(draftForNewDialog("other", [creating({ prompt: "do it" })], "/repo")).toBe("other");
    expect(draftForNewDialog("do it", [creating({ prompt: "do it", repoRoot: "/x" })], "/repo")).toBe(
      "do it",
    );
  });
});

describe("clearsDraft", () => {
  it("clears only the prompt the create carried", () => {
    expect(clearsDraft("do it", "do it")).toBe(true);
    expect(clearsDraft("a newer draft", "do it")).toBe(false);
    expect(clearsDraft("", "")).toBe(false);
    // Stored as typed, sent trimmed.
    expect(clearsDraft("do it\n", "do it")).toBe(true);
    expect(clearsDraft("  do it  ", "do it")).toBe(true);
    // Cut short by the draft cap: still the draft of what was sent.
    const long = "x".repeat(9000);
    expect(clearsDraft(long.slice(0, 8192), long)).toBe(true);
    expect(clearsDraft("do", "do it")).toBe(false);
  });
});

describe("createSteps", () => {
  const origin = { createFromOrigin: true, outfit: false };
  it("fetches for a new branch cut from origin's default", () => {
    expect(createSteps({ kind: "new_branch" }, origin)).toEqual([
      "checking",
      "fetching",
      "checking_out",
    ]);
  });
  it("does not fetch for a picked start point, or when cutting from the main checkout", () => {
    expect(createSteps({ kind: "new_branch", start_point: "refs/heads/dev" }, origin)).not.toContain(
      "fetching",
    );
    expect(
      createSteps({ kind: "new_branch" }, { createFromOrigin: false, outfit: false }),
    ).not.toContain("fetching");
  });
  it("fetches for a remote branch", () => {
    expect(
      createSteps({ kind: "remote_branch", remote_ref: "origin/x" }, origin),
    ).toContain("fetching");
  });
  it("carries over only a spin-off that asked to, and pins only with a profile", () => {
    expect(
      createSteps({ kind: "worktree", from_path: "/a", carry_over: true }, { createFromOrigin: true, outfit: true }),
    ).toEqual(["checking", "checking_out", "carrying_over", "outfit"]);
    expect(createSteps({ kind: "worktree", from_path: "/a" }, origin)).toEqual([
      "checking",
      "checking_out",
    ]);
  });
});

describe("stepsShown / stepState", () => {
  it("adds a reported step that was not expected, in the daemon's order", () => {
    expect(stepsShown(["checking", "checking_out"], "fetching")).toEqual([
      "checking",
      "fetching",
      "checking_out",
    ]);
  });
  it("never lists the daemon's bookkeeping step, and shows every step done during it", () => {
    const shown = stepsShown(["checking", "checking_out"], "finishing");
    expect(shown).toEqual(["checking", "checking_out"]);
    expect(shown.map((s) => stepState(s, "finishing"))).toEqual(["done", "done"]);
  });
  it("treats the first step as under way before the first report", () => {
    expect(stepState("checking", null)).toBe("active");
    expect(stepState("checking_out", null)).toBe("pending");
  });
  it("marks earlier steps done and later ones pending", () => {
    expect(stepState("fetching", "checking_out")).toBe("done");
    expect(stepState("checking_out", "checking_out")).toBe("active");
    expect(stepState("outfit", "checking_out")).toBe("pending");
  });
});

describe("originPhrase", () => {
  it("names a picked start point by its short name", () => {
    expect(
      originPhrase(
        { kind: "new_branch", start_point: "refs/remotes/origin/dev" },
        { createFromOrigin: true },
      ),
    ).toBe("from origin/dev");
  });
  it("names the spin-off source, and a carry-over", () => {
    expect(
      originPhrase(
        { kind: "worktree", from_path: "/a", carry_over: true },
        { createFromOrigin: true, spinOffLabel: "Fix login" },
      ),
    ).toBe("spun off Fix login, with its changes");
  });
});

describe("elapsedLabel", () => {
  it("reads seconds, then minutes and padded seconds", () => {
    expect(elapsedLabel(4900)).toBe("4s");
    expect(elapsedLabel(65_000)).toBe("1m 05s");
    expect(elapsedLabel(-5)).toBe("0s");
  });
});

describe("newProgressKey", () => {
  it("is fresh each time and fits the daemon's 64-byte limit", () => {
    const a = newProgressKey();
    expect(a).not.toBe(newProgressKey());
    expect(a.length).toBeLessThanOrEqual(64);
  });
});

describe("laterPhase", () => {
  it("keeps the furthest step when an older answer arrives late", () => {
    expect(laterPhase(null, "fetching")).toBe("fetching");
    expect(laterPhase("checking_out", "fetching")).toBe("checking_out");
    expect(laterPhase("fetching", "outfit")).toBe("outfit");
  });
});

describe("agentStartMessage", () => {
  const file = (name: string) => new File(["x"], name);
  const io = (fail = false) => {
    const calls: string[] = [];
    return {
      calls,
      reserve: async (id: string) => {
        calls.push(`reserve ${id}`);
      },
      upload: async (id: string, _f: Blob, name: string) => {
        calls.push(`upload ${id} ${name}`);
        if (fail) throw new Error("disk full");
        return `/tmp/pastes/${name}`;
      },
    };
  };

  it("uploads the files without a path, against the session, and mentions every path", async () => {
    const up = io();
    const text = await agentStartMessage(
      "fix it",
      [
        { file: file("shot.png"), path: null },
        { file: file("known.txt"), path: "/home/me/known.txt" },
      ],
      "s1",
      up,
    );
    expect(up.calls).toEqual(["reserve s1", "upload s1 shot.png"]);
    expect(text).toBe('fix it\n\n@"/tmp/pastes/shot.png" @"/home/me/known.txt"');
  });

  it("reserves nothing when every file already has a path", async () => {
    const up = io();
    expect(await agentStartMessage("go", [{ file: file("a"), path: "/a" }], "s", up)).toBe('go\n\n@"/a"');
    expect(up.calls).toEqual([]);
  });

  it("leaves the start to the window when a file will not go up", async () => {
    expect(await agentStartMessage("go", [{ file: file("a.png"), path: null }], "s", io(true))).toBeNull();
  });

  it("leaves it to the window for a path no message can carry, or no prompt", async () => {
    expect(await agentStartMessage("go", [{ file: file("a"), path: "/a\nb" }], "s", io())).toBeNull();
    expect(await agentStartMessage("  ", [], "s", io())).toBeNull();
  });
});

describe("launchClearsDraft", () => {
  it("matches the draft against the text before the files' mentions", () => {
    const sent = 'fix it\n\n@"/tmp/pastes/shot.png" @"/home/me/known.txt"';
    expect(launchClearsDraft("fix it\n", sent)).toBe(true);
    expect(launchClearsDraft("something newer", sent)).toBe(false);
  });

  it("matches a message with no files as it is", () => {
    expect(launchClearsDraft("  fix it ", "fix it")).toBe(true);
  });

  it("keeps a blank line the person typed, when no mention follows it", () => {
    const sent = "first part\n\nsecond part";
    expect(launchClearsDraft("first part", sent)).toBe(false);
    expect(launchClearsDraft(sent, sent)).toBe(true);
  });

  it("never clears an empty draft", () => {
    expect(launchClearsDraft("", '@"/tmp/pastes/shot.png"')).toBe(false);
  });
});
