<script lang="ts">
	import { client } from '#lib/api/client.ts';
	import { GENERIC_ERROR_MESSAGE, errorMessage, unreadableFolderMessage } from '#lib/api/errors.ts';
	import * as m from '#lib/paraglide/messages.js';
	import type { components } from '#lib/api/schema.js';
	import { contentTypeLabel } from '#lib/content-labels.ts';
	import type { FolderView } from '#lib/content-types.ts';
	import { LatestRequest } from '#lib/latest-request.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import ScanProgress from '#lib/components/scan-progress.svelte';
	import { Spinner } from '#lib/components/ui/spinner/index.ts';
	import WarningBand from '#lib/components/warning-band.svelte';
	import { formatNumber } from '#lib/format.ts';

	type ContentType = components['schemas']['ContentType'];
	type Visibility = components['schemas']['Visibility'];

	type Props = {
		open: boolean;
		/** 登録しようとしているコンテンツの種類。件数の数え方と文言が変わる。 */
		contentType: ContentType;
		/** 件数を数える絶対パス。 */
		path: string;
		/** 画面に出す場所 (→ `#lib/root-location.ts`)。 */
		pathLabel: string;
		/**
		 * 実際の見え方。設定ではなく、親グループの公開範囲を重ねた値を渡す
		 * (→ docs/folders.md「登録前の確認」)。
		 */
		visibility: Visibility;
		/** 一覧の表示で索引する拡張子 (カンマ区切り)。件数の数え方を絞り込む。 */
		includePatterns?: string;
		excludePatterns?: string;
		/** フォルダーの見せ方。ライブラリでは、読めない場所があると索引できないことを伝える。 */
		view?: FolderView;
		/** 編集ページの保存か。作るときの「登録」でなく「保存」の言い方にする。 */
		editing?: boolean;
		/** 数えられなくても保存できるか。場所を変えない保存で、NAS などが外れている間も公開範囲を変えられるように渡す。 */
		countOptional?: boolean;
		/** 保存処理中か。確認後の送信は呼び出し側が行う。 */
		saving?: boolean;
		/** 保存に続くスキャンの進み具合。押したボタンの近くに出す (→ docs/archive.md「スキャン」)。 */
		progress?: string;
		/** 進み具合の横の「中止」で呼ぶ。 */
		oncancelscan?: () => Promise<void>;
		onconfirm: () => void;
	};

	let {
		open = $bindable(),
		contentType,
		path,
		pathLabel,
		visibility,
		includePatterns,
		excludePatterns,
		view = 'folder',
		editing = false,
		countOptional = false,
		saving = false,
		progress,
		oncancelscan,
		onconfirm
	}: Props = $props();

	let count = $state<number | null>(null);
	let truncated = $state(false);
	/** 最初に読めなかった場所。読めない場所があると、アーカイブは再スキャンできない (→ docs/archive.md「スキャン」)。 */
	let unreadable = $state<string | null>(null);
	let hasHtmlPages = $state(false);
	let loading = $state(false);
	let loadError = $state('');

	// 閉じた後や対象パスが変わった後に古い応答が届くと、別のパスの件数を出してしまう。
	const requests = new LatestRequest();

	// 開くたびに数え直す。件数は確認のためにその場で数えるだけで保持しない
	// (→ docs/folders.md「登録前の確認」)。
	// 前の件数は、数え始めるときに消す。閉じるアニメーションの間に、件数や注意が消えて見えないようにするため。
	$effect(() => {
		if (!open) {
			requests.invalidate();
			return;
		}
		countFiles(path, includePatterns, excludePatterns);
	});

	async function countFiles(
		target: string,
		targetInclude: string | undefined,
		targetExclude: string | undefined
	) {
		const isCurrent = requests.begin();
		loading = true;
		loadError = '';
		count = null;
		truncated = false;
		unreadable = null;
		hasHtmlPages = false;
		try {
			const { data, error, response } = await client.GET('/api/v1/fs/count', {
				params: {
					query: { path: target, includePatterns: targetInclude, excludePatterns: targetExclude }
				}
			});
			if (!isCurrent()) return;
			if (!response.ok || !data) {
				loadError = errorMessage(error);
				return;
			}
			count = data.count;
			truncated = data.truncated;
			unreadable = data.unreadable ?? null;
			hasHtmlPages = data.hasHtmlPages;
		} catch {
			if (isCurrent()) loadError = GENERIC_ERROR_MESSAGE();
		} finally {
			if (isCurrent()) loading = false;
		}
	}

	let formattedCount = $derived(formatNumber(count));
	let archiveUnscannable = $derived(view === 'library' && unreadable !== null);

	/** 件数の見出し。打ち切られた場合は下限値であることを示す。 */
	let countHeadline = $derived(
		count === null
			? ''
			: truncated
				? m.confirm_register_count_truncated()
				: m.confirm_register_count({ count })
	);

	/**
	 * 実効的な閲覧範囲の説明 (→ docs/folders.md「登録前の確認」)。
	 * 件数が打ち切られたときは、見出しと同じく下限であることを示す。
	 */
	let scopeMessage = $derived.by(() => {
		const params = { count: formattedCount };
		if (visibility === 'public') {
			if (count === null) return m.confirm_register_scope_folder_public_uncounted();
			return truncated
				? m.confirm_register_scope_folder_public_truncated(params)
				: m.confirm_register_scope_folder_public(params);
		}
		if (visibility === 'authenticated') return m.confirm_register_scope_folder_authenticated();
		if (visibility === 'private') return m.confirm_register_scope_folder_private();
		return m.confirm_register_scope_folder_hidden();
	});
</script>

<Dialog.Root bind:open>
	<Dialog.Content
		class="sm:max-w-lg"
		showCloseButton={!saving}
		escapeKeydownBehavior={saving ? 'ignore' : 'close'}
		interactOutsideBehavior={saving ? 'ignore' : 'close'}
	>
		<Dialog.Header class="text-left">
			<Dialog.Title>
				{editing ? m.confirm_register_save_title() : m.confirm_register_title()}
			</Dialog.Title>
		</Dialog.Header>
		<Dialog.Body>
			<dl class="min-w-0 text-sm">
				<div class="flex min-w-0 gap-4 border-b border-divider pb-4">
					<dt class="w-16 shrink-0 text-xs text-muted-foreground">
						{m.contents_type_label()}
					</dt>
					<dd class="flex-1">{contentTypeLabel(contentType, view)}</dd>
				</div>
				<div class="flex min-w-0 gap-4 border-b border-divider py-4">
					<dt class="w-16 shrink-0 text-xs text-muted-foreground">
						{m.confirm_register_path_label()}
					</dt>
					<!-- パスは省略せず折り返す。この画面の用は「指定を間違えていないか
				     確かめること」なので、末尾を切ると役に立たない。 -->
					<dd class="min-w-0 flex-1 text-sm wrap-anywhere">{pathLabel}</dd>
				</div>
			</dl>

			{#if loadError !== ''}
				<p class="text-sm text-destructive">{loadError}</p>
				{#if countOptional}
					<WarningBand>
						<p class="text-sm leading-relaxed">{scopeMessage}</p>
					</WarningBand>
				{/if}
			{:else if loading}
				<Spinner aria-label={m.confirm_register_counting()} />
			{:else if count !== null}
				<p class="flex items-baseline gap-2.5">
					<span class="text-4xl leading-none tracking-tight">{formattedCount}</span>
					<span class="text-sm text-muted-foreground">{countHeadline}</span>
				</p>
				{#if unreadable !== null}
					<p class="text-sm text-destructive">{unreadableFolderMessage(unreadable)}</p>
				{/if}

				<!-- 読めない場所があるアーカイブは、直すまで1件も索引されないので「N 個が索引されます」は出さない。 -->
				<WarningBand>
					{#if !archiveUnscannable}
						<p class="text-sm leading-relaxed">{scopeMessage}</p>
					{/if}
					<p
						class={['text-xs leading-relaxed text-warning-muted', !archiveUnscannable && 'mt-1.5']}
					>
						{m.confirm_register_note_folder()}
					</p>
				</WarningBand>
				<!-- 見せ方は登録した後に選ぶ (→ docs/folders.md「フォルダー」) ので、選べることをここで伝える。 -->
				{#if hasHtmlPages && !editing}
					<p class="text-sm text-muted-foreground">{m.confirm_register_note_html_pages()}</p>
				{/if}
			{/if}
			{#if progress && oncancelscan}
				<ScanProgress message={progress} oncancel={oncancelscan} />
			{:else if progress}
				<p role="status" class="text-sm text-muted-foreground">{progress}</p>
			{/if}
		</Dialog.Body>

		<Dialog.Footer>
			<Button type="button" variant="outline" disabled={saving} onclick={() => (open = false)}>
				{m.confirm_register_back()}
			</Button>
			<LoadingButton
				type="button"
				loading={saving}
				disabled={(loadError !== '' && !countOptional) || loading}
				onclick={onconfirm}
			>
				{editing ? m.action_save() : m.confirm_register_action()}
			</LoadingButton>
		</Dialog.Footer>
	</Dialog.Content>
</Dialog.Root>
