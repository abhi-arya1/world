// Cloudflare Worker for world.abhia.dev:
// - Case-insensitive /SKILL.md served as text/markdown
// - Static Astro docs, homepage, and /install.sh via ASSETS

interface Env {
  ASSETS: Fetcher;
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    if (url.pathname.toLowerCase() === "/skill.md") {
      url.pathname = "/SKILL.md";
      const res = await env.ASSETS.fetch(new Request(url.toString(), request));
      const headers = new Headers(res.headers);
      headers.set("content-type", "text/markdown; charset=utf-8");
      headers.set("cache-control", "public, max-age=300");
      return new Response(res.body, { status: res.status, headers });
    }
    return env.ASSETS.fetch(request);
  },
};
