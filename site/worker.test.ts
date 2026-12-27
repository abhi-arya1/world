import { describe, expect, test } from "bun:test";
import worker from "./worker";

function makeEnv(handler?: (url: string) => Response) {
  return {
    ASSETS: {
      fetch: async (req: Request) => {
        const u = new URL(req.url);
        if (handler) return handler(u.pathname);
        return new Response(`asset:${u.pathname}`, { status: 200 });
      },
    },
  } as any;
}

describe("world-site worker", () => {
  test("serves /skill.md case-insensitively as markdown", async () => {
    let seen = "";
    const env = makeEnv((p) => {
      seen = p;
      return new Response("# World Skill\n", { status: 200 });
    });
    const res = await worker.fetch(new Request("https://world.abhia.dev/skill.md"), env);
    expect(res.status).toBe(200);
    expect(seen).toBe("/SKILL.md");
    expect(res.headers.get("content-type")).toContain("text/markdown");
  });

  test("passes other routes straight to ASSETS", async () => {
    const res = await worker.fetch(new Request("https://world.abhia.dev/install.sh"), makeEnv());
    expect(res.status).toBe(200);
    expect(await res.text()).toBe("asset:/install.sh");
  });
});
