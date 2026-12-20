<script lang="ts">
	import { breadcrumbLinkClass, pathCrumbs } from '#lib/breadcrumb.ts';

	type Props = {
		/** フォルダー・共有の名前。パスの先頭の段に出す。 */
		rootName: string;
		/** 今いるフォルダーの中のパス ('a/b')。直下なら ''。 */
		path: string;
		/** フォルダーの中のパス ('' は直下) の一覧へのリンク。 */
		href: (path: string) => string;
	};

	let { rootName, path, href }: Props = $props();

	let crumbs = $derived(pathCrumbs(path));
</script>

<!-- フォルダー・共有の中を辿る画面のパンくずの、名前から後ろ (/ 名前 / a / b)。今いる段だけリンクにしない。
     パンくずは常に URL で移る (a タグ)。ブラウザーの戻る・進むが自然に効くよう、画面の状態だけでパスを書き換えない。 -->
<span aria-hidden="true">/</span>
{#if crumbs.length === 0}
	<span>{rootName}</span>
{:else}
	<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
	<a href={href('')} class={breadcrumbLinkClass}>{rootName}</a>
{/if}
{#each crumbs as crumb, index (crumb.path)}
	<span aria-hidden="true">/</span>
	{#if index === crumbs.length - 1}
		<span>{crumb.name}</span>
	{:else}
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- withQuery() の戻り値で静的に追えない (→ AGENTS.md「コードの規約」) -->
		<a href={href(crumb.path)} class={breadcrumbLinkClass}>{crumb.name}</a>
	{/if}
{/each}
