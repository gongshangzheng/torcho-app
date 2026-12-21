import { describe, expect, test } from "bun:test";
import { checkExample, checkMarkdown, commandPage, type Reference } from "./docs";

const ref: Reference = {
  help: "Usage:\n  torcho-app status\n  torcho-app ls\n  torcho-app do <command> [args]\n  torcho-app commands\n  torcho-app --skill\n  torcho-app --version\n",
  commands: [{ name: "pane.split", about: "Split a pane.", args: [{ name: "direction", required: true }] }],
};

describe("CLI examples", () => {
  test("validates commands and named arguments without executing examples", () => {
    for (const source of ["torcho-app", "torcho-app ls", "torcho-app --help", "torcho-app --skill", "torcho-app do pane.split --direction right", `torcho-app do pane.split '{"direction":"right"}'`]) {
      expect(checkExample(source, ref)).toEqual([]);
    }
    expect(checkExample("torcho-app wat", ref)).toEqual(["unknown command or flag: wat"]);
    expect(checkExample("torcho-app ls && torcho-app wat", ref)).toEqual(["unknown command or flag: wat"]);
    expect(checkExample("torcho-app --wat", ref)).toHaveLength(1);
    expect(checkExample("torcho-app ls --wat", ref)).toHaveLength(1);
    expect(checkExample("torcho-app do pane.wat", ref)).toHaveLength(1);
    expect(checkExample("torcho-app do pane.split --wat right", ref)).toHaveLength(1);
    expect(checkExample("torcho-app do pane.split --direction=right", ref)).toContain("unknown flag for do: --direction=right");
    expect(checkExample("torcho-app do pane.split --direction='right'", ref)).toContain("unknown flag for do: --direction=right");
    expect(checkExample('torcho-app ls "--wat"', ref)).toEqual(["unknown flag for ls: --wat"]);
    expect(checkExample('torcho-app do pane.split "--wat" right', ref)).toEqual(["unknown flag for do: --wat"]);
    expect(checkExample('torcho-app do pane.split "--direction" "right"', ref)).toEqual([]);
    expect(checkExample("torcho-app do pane.split --direction", ref)).toEqual(["missing value for --direction"]);
  });

  test("ignores flags inside quotes and comments, and other programs", () => {
    expect(checkExample(`torcho-app do pane.split --direction '--not-a-flag' # --comment`, ref)).toEqual([]);
    expect(checkExample("curl --not-our-flag https://example.org", ref)).toEqual([]);
    expect(checkExample("torcho-app ls | other --not-our-flag", ref)).toEqual([]);
    expect(checkExample("torcho-app do pane.split --direction torcho-app", ref)).toEqual([]);
  });

  test("reports inline and fenced examples with file and line", () => {
    expect(checkMarkdown("README.md", "Text `torcho-app wat`.\n\n```sh\ntorcho-app ls --wat\n```", ref)).toEqual([
      "README.md:1: unknown command or flag: wat",
      "README.md:4: unknown flag for ls: --wat",
    ]);
    expect(checkMarkdown("docs/example.md", "~~~sh\ntorcho-app do pane.split \\\n  --wat right\n~~~", ref)).toEqual(["docs/example.md:2: unknown flag for do: --wat"]);
    expect(checkMarkdown("README.md", "Plain prose torcho-app wat is not code.", ref)).toEqual([]);
  });
});

test("command reference comes from the catalog", () => {
  const page = commandPage(ref.commands);
  expect(page).toContain("## `pane.split`");
  expect(page).toContain("| `direction` | yes |");
  expect(page).toContain("Split a pane.");
  expect(checkMarkdown("docs/commands.md", page, ref)).toEqual([]);
});

