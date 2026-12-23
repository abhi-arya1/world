interface Env {
  ASSETS: {
    fetch(request: Request): Promise<Response>;
  };
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    if (url.pathname.toLowerCase() === '/skill.md') {
      const assetUrl = new URL('/SKILL.md', url.origin);
      const res = await env.ASSETS.fetch(new Request(assetUrl, request));
      const headers = new Headers(res.headers);
      headers.set('content-type', 'text/markdown; charset=utf-8');
      headers.set('cache-control', 'public, max-age=300');
      return new Response(res.body, {
        status: res.status,
        statusText: res.statusText,
        headers,
      });
    }
    return env.ASSETS.fetch(request);
  },
};
