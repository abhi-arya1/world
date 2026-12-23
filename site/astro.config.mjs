import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
  site: 'https://world.abhia.dev',
  integrations: [
    starlight({
      title: 'World',
      description: 'Give your AI agent its own screen on your Mac or Linux machine. Watch live, take over in one click, and never share your mouse.',
      logo: {
        src: './public/icon.png',
        alt: 'World',
      },
      favicon: '/favicon.ico',
      social: [
        { icon: 'github', label: 'GitHub', href: 'https://github.com/abhi-arya1/world' },
      ],
      editLink: {
        baseUrl: 'https://github.com/abhi-arya1/world/edit/main/site/',
      },
      customCss: ['./src/styles/starlight-world.css'],
      sidebar: [
        { label: 'Overview', slug: 'docs' },
        { label: 'Getting Started', slug: 'docs/getting-started' },
        { label: 'Isolated Displays', slug: 'docs/displays' },
        { label: 'World app', slug: 'docs/world-app' },
        { label: 'Connect Your AI', slug: 'docs/agents' },
        { label: 'Tailscale & Remote Desktops', slug: 'docs/tailscale' },
        { label: 'Customize ~/.world', slug: 'docs/customization' },
        { label: 'Benchmarks', slug: 'docs/benchmarks' },
        { label: 'CLI Reference', slug: 'docs/cli-reference' },
      ],
    }),
  ],
});
