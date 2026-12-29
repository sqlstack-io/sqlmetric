import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import { pluginLineNumbers } from '@expressive-code/plugin-line-numbers';
import starlightLlmsTxt from 'starlight-llms-txt';
import { outputLanguage, sqlmetricDark, sqlmetricLight } from './src/code-themes.mjs';
import { redirects, sidebar } from './src/navigation.mjs';

// The homepage links public/styles.css, which keeps its name; a version from its content makes
// browsers fetch it again whenever it changes.
const versionHomepageStyles = {
	name: 'version-homepage-styles',
	hooks: {
		'astro:build:done': async ({ dir }) => {
			const version = createHash('sha256').update(await readFile(new URL('styles.css', dir))).digest('hex').slice(0, 8);
			const page = new URL('index.html', dir);
			const html = await readFile(page, 'utf8');
			if (!html.includes('href="styles.css"')) throw new Error('index.html no longer links href="styles.css"');
			await writeFile(page, html.replace('href="styles.css"', `href="/styles.css?v=${version}"`));
		},
	},
};

export default defineConfig({
	site: 'https://sqlmetric.io',
	redirects,
	integrations: [
		versionHomepageStyles,
		starlight({
			title: 'SQLMetric',
			description: 'Define metrics once in TOML, query them from the command line or over MCP, and compile them to SQL in Python.',
			logo: {
				light: './src/assets/logo-light.png',
				dark: './src/assets/logo-dark.png',
				replacesTitle: true,
			},
			favicon: '/favicon.svg?v=gold-bars-1',
			head: [
				// Fetch the fonts with the page, so text doesn't paint in a fallback and then swap.
				{ tag: 'link', attrs: { rel: 'preload', href: '/fonts/inter-latin-wght-normal.woff2', as: 'font', type: 'font/woff2', crossorigin: '' } },
				{ tag: 'link', attrs: { rel: 'preload', href: '/fonts/ibm-plex-mono-latin-400-normal.woff2', as: 'font', type: 'font/woff2', crossorigin: '' } },
				{ tag: 'link', attrs: { rel: 'preload', href: '/fonts/ibm-plex-mono-latin-500-normal.woff2', as: 'font', type: 'font/woff2', crossorigin: '' } },
				{ tag: 'link', attrs: { rel: 'preload', href: '/fonts/space-grotesk-latin-wght-normal.woff2', as: 'font', type: 'font/woff2', crossorigin: '' } },
				// Starlight places its adaptive SVG after these explicit fallbacks.
				{ tag: 'link', attrs: { rel: 'icon', type: 'image/png', sizes: '128x128', href: '/favicon.png?v=gold-bars-1', media: '(prefers-color-scheme: light)' } },
				{ tag: 'link', attrs: { rel: 'icon', type: 'image/png', sizes: '128x128', href: '/favicon-dark.png?v=gold-bars-1', media: '(prefers-color-scheme: dark)' } },
				{ tag: 'meta', attrs: { property: 'og:image', content: 'https://sqlmetric.io/assets/og-sqlmetric-card.png' } },
				{ tag: 'meta', attrs: { property: 'og:image:width', content: '1200' } },
				{ tag: 'meta', attrs: { property: 'og:image:height', content: '630' } },
				{ tag: 'meta', attrs: { name: 'twitter:image', content: 'https://sqlmetric.io/assets/og-sqlmetric-card.png' } },
			],
			social: [
				{ icon: 'github', label: 'GitHub', href: 'https://github.com/sqlstack-io/sqlmetric' },
				{ icon: 'discord', label: 'Discord', href: 'https://discord.com/invite/gATNYuBK6' },
			],
			components: {
				PageFrame: './src/components/PageFrame.astro',
				TwoColumnContent: './src/components/TwoColumnContent.astro',
				Header: './src/components/Header.astro',
				PageTitle: './src/components/PageTitle.astro',
				SiteTitle: './src/components/SiteTitle.astro',
				Pagination: './src/components/Pagination.astro',
				ThemeSelect: './src/components/ThemeSelect.astro',
				Footer: './src/components/Footer.astro',
			},
			customCss: ['./src/styles/fonts.css', './src/styles/sqlmetric.css'],
			expressiveCode: {
				themes: [sqlmetricDark, sqlmetricLight],
				shiki: { langs: [outputLanguage] },
				plugins: [pluginLineNumbers()],
				defaultProps: {
					showLineNumbers: true,
					// Plain boxes for shell snippets, without the fake terminal title bar. Command output has no line numbers.
					overridesByLang: {
						'bash,sh,shell,zsh,powershell': { frame: 'none' },
						'output,console,text,txt,plaintext,ansi': { frame: 'none', showLineNumbers: false },
					},
				},
				styleOverrides: {
					borderRadius: '0',
					borderWidth: '1px',
					codeFontFamily: 'var(--sl-font-mono)',
					codeFontSize: '13px',
					codeLineHeight: '1.65',
					uiFontFamily: 'var(--sl-font)',
					frames: {
						shadowColor: 'transparent',
						inlineButtonBorder: 'transparent',
						inlineButtonBackgroundIdleOpacity: '0',
						inlineButtonBackgroundHoverOrFocusOpacity: '0.08',
						inlineButtonForeground: 'var(--sqm-muted)',
						frameBoxShadowCssValue: 'none',
						editorTabBarBackground: 'var(--sqm-code-bg)',
						editorActiveTabBackground: 'var(--sqm-code-bg)',
						editorActiveTabIndicatorTopColor: 'var(--sqm-primary)',
						editorTabBarBorderBottomColor: 'var(--sqm-line)',
						terminalTitlebarBackground: 'var(--sqm-code-bg)',
						terminalTitlebarBorderBottomColor: 'var(--sqm-line)',
						terminalTitlebarDotsOpacity: '0.35',
						terminalBackground: 'var(--sqm-code-bg)',
					},
					borderColor: 'var(--sqm-line)',
				},
			},
			sidebar,
			plugins: [
				starlightLlmsTxt({
					projectName: 'SQLMetric',
					description:
						'SQLMetric is a free, open-source semantic layer: define metrics once in TOML, query them from the command line or over MCP, and compile them to SQL in Python.',
				}),
			],
		}),
	],
});
