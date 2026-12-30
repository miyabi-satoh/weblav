<script lang="ts">
	import { LeaveGuard } from '#lib/leave-guard.svelte.ts';
	import {
		sectionHeadingClass,
		adminPageClass,
		sectionCardClass,
		sectionGridClass
	} from '#lib/page-layout.ts';
	import { masonry } from '#lib/masonry.ts';
	import { tick, untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import { refreshAll } from '$app/navigation';
	import { page } from '$app/state';
	import { isAdmin } from '#lib/auth.ts';
	import { client } from '#lib/api/client.ts';
	import { FormDirtyState } from '#lib/form-dirty.svelte.ts';
	import { GENERIC_ERROR_MESSAGE } from '#lib/api/errors.ts';
	import {
		type ContentFormPart,
		ContentFormState,
		contentFormEffectiveVisibility,
		contentFormVisibilityError,
		contentFormVisibilityNote,
		fetchFreshContent
	} from '#lib/content-form.svelte.ts';
	import { ancestorPath, byIdMap, selfAndAncestors } from '#lib/content-tree.ts';
	import { contentKind, isDirectoryContentType, isPathContentType } from '#lib/content-types.ts';
	import { cancelScan } from '#lib/archive-scan.ts';
	import { archiveRescan } from '#lib/archive-rescan.svelte.ts';
	import { parentPath } from '#lib/path-trail.ts';
	import ScanProgress from '#lib/components/scan-progress.svelte';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import {
		canHoldContentOf,
		effectiveVisibilityUnder,
		loosenedByReparent,
		selectableVisibilities
	} from '#lib/visibility.ts';
	import { contentPathLabel } from '#lib/root-location.ts';
	import { visibilityLabel } from '#lib/content-labels.ts';
	import { formatNumber } from '#lib/format.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { visibilityChangeCounts } from '#lib/visibility-preview.ts';
	import ConfirmDialog from '#lib/components/confirm-dialog.svelte';
	import ConfirmRegister from '#lib/components/confirm-register.svelte';
	import ContentForm from '#lib/components/content-form.svelte';
	import * as Field from '#lib/components/ui/field/index.ts';
	import * as Select from '#lib/components/ui/select/index.ts';
	import DirPicker from '#lib/components/dir-picker.svelte';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import LeaveConfirmDialog from '#lib/components/leave-confirm-dialog.svelte';
	import ContentDeleteDialog from '#lib/components/content-delete-dialog.svelte';
	import DeleteSection from '#lib/components/delete-section.svelte';
	import { contentEditBack } from '#lib/content-edit-back.ts';
	import { gotoWithoutLeaveConfirm } from '#lib/leave-confirm.ts';
	import type { components } from '#lib/api/schema.js';
	import type { PageProps } from './$types';

	type Visibility = components['schemas']['Visibility'];

	let { data }: PageProps = $props();

	// 保存を押したときに取り直した値でも置き換える (→ `syncWithLatest`)。
	let content = $derived(data.content);
	let contents = $derived(data.contents);
	let contentById = $derived(byIdMap(contents));
	let canSeeFullPath = $derived(isAdmin(page.data.user));

	// 削除は「削除」の区画から開く (→ docs/ui.md「編集ページの区画」)。消したら戻り先へ移る。
	let deletingContent = $state<typeof content | null>(null);
	let deleteNotes = $derived([
		m.common_delete_section_irreversible(),
		...(content.type === 'group' ? [m.contents_delete_confirm_group_note()] : []),
		...(isPathContentType(content.type) ? [m.contents_delete_section_files_note()] : [])
	]);

	// 別のコンテンツへ移るとレイアウトの `{#key}` でページごと作り直すので、読み込みは初回だけでよい。
	const form = new ContentFormState();
	form.loadFrom(
		untrack(() => data.content),
		untrack(() => canSeeFullPath)
	);

	// 作成者の付け替えは admin だけ (→ docs/access.md「ロールと操作」)。
	// 基本情報の区画の保存ボタンで一緒に保存する。
	let canChangeCreator = $derived(isAdmin(page.data.user));
	let creatorId = $state(untrack(() => String(data.content.createdBy ?? '')));
	const creatorDirty = new FormDirtyState(() => creatorId);
	creatorDirty.markPristine();
	let creatorChanged = $derived(canChangeCreator && creatorDirty.dirty);

	// 区画ごとに保存する (→ docs/ui.md「編集ページの区画」)。保存ボタンは、その区画の変更だけで決める。
	let commonDirty = $derived(form.partDirty('common') || creatorChanged);
	let specificDirty = $derived(form.partDirty('specific'));
	// 離れるときの確認は、どの区画の変更でも出す。
	let dirty = $derived(commonDirty || specificDirty);

	// 種類ごとの項目の区画の見出し。グループには種類ごとの項目が無い。
	let specificTitle = $derived.by(() => {
		if (content.type === 'link') return m.contents_edit_link_title();
		if (content.type === 'folder') return m.contents_edit_folder_title();
		if (content.type === 'shortcut') return m.contents_edit_shortcut_title();
		return null;
	});

	function partDirty(part: ContentFormPart): boolean {
		return part === 'common' ? commonDirty : specificDirty;
	}

	function creatorSelectLabel(value: string): string {
		if (value === '') return m.common_none();
		return (
			data.users.find((user) => String(user.id) === value)?.username ??
			content.createdByUsername ??
			''
		);
	}

	/** 保存している区画。保存中はどの区画の保存ボタンも押せなくする。 */
	let savingPart = $state<ContentFormPart | null>(null);
	let saving = $derived(savingPart !== null);
	/** 確認の窓を開いている保存の区画。確認の窓には、その区画の項目だけを変えた後の値を見せる。 */
	let confirmingPart = $state<ContentFormPart>('common');
	/** 保存に続くスキャンの進み具合。確認の窓の、押したボタンの近くに出す。 */
	let scanProgress = $state<string | undefined>();

	let dirPickerOpen = $state(false);
	let confirmRegisterOpen = $state(false);
	let confirmLoosenedOpen = $state(false);
	/** 確認の窓に見せる、広がる見え方。保存すると `loosened` は消えるので、閉じ終わるまで出せるよう開いたときの値を持つ。 */
	let loosenedNotice = $state<typeof loosened>(null);
	let confirmVisibilityOpen = $state(false);
	/** 保存すると見えるファイルがどう変わるか。数えられなかったときは `null`。 */
	let visibilityChange = $state<VisibilityPreview | null>(null);

	type VisibilityPreview = components['schemas']['VisibilityPreview'];

	const errorDialog = new ErrorDialogState();
	const rescan = archiveRescan();

	let visibilityOptions = $derived(
		selectableVisibilities(
			content,
			form.parentIdValue == null ? null : contentById.get(form.parentIdValue)
		)
	);
	// 「作成者のみ」のグループを親に選ぶと、中に置けるのは「作成者のみ」だけになるので、それにする
	// (→ docs/access.md「作成者のみのグループ」)。選んだ欄のすぐ下に出るので、黙って変わることにはならない。
	// 親を選び直してそのグループの外へ出したら、切り替える前の公開範囲に戻す。
	// 戻すのは、切り替えたときと同じコンテンツの同じ保存済みの状態のまま編集を続けているときだけ。
	// 保存した後や別のコンテンツへ移った後に、前の値を持ち込まないため。
	let beforePrivateParent: { id: number; saved: Visibility; visibility: Visibility } | null = null;
	$effect(() => {
		if (!visibilityOptions.includes(form.visibility)) {
			beforePrivateParent = {
				id: content.id,
				saved: content.visibility,
				visibility: form.visibility
			};
			form.visibility = visibilityOptions[0];
		} else if (beforePrivateParent !== null && visibilityOptions.length > 1) {
			const { id, saved, visibility } = beforePrivateParent;
			beforePrivateParent = null;
			if (
				id === content.id &&
				saved === content.visibility &&
				visibilityOptions.includes(visibility)
			)
				form.visibility = visibility;
		}
	});
	let visibilityError = $derived(contentFormVisibilityError(form, content, contents));
	let visibilityNote = $derived(contentFormVisibilityNote(form, contentById));
	let effectiveFormVisibility = $derived(contentFormEffectiveVisibility(form, contentById));

	// パスか公開範囲が変わったときだけ確認を出す。タイトルだけの変更で巨大なツリーを数え直さないため。
	// パスは種類ごとの区画、公開範囲は基本情報の区画にあるので、保存する区画の側の変更だけを見る。
	function needsRegisterConfirm(part: ContentFormPart): boolean {
		if (!isDirectoryContentType(form.type) || form.path === '') return false;
		return part === 'specific'
			? content.path !== form.path || (form.webSite && !content.webSite)
			: content.visibility !== form.visibility;
	}

	// 確認の窓に見せる値。保存しない区画の項目は保存済みの値にする。
	let confirmSpecific = $derived(confirmingPart === 'specific');
	let confirmVisibility = $derived(
		confirmSpecific
			? effectiveVisibilityUnder(content.visibility, content.parentId, contentById)
			: effectiveFormVisibility
	);
	let confirmPathLabel = $derived(
		confirmSpecific ? form.pathLabel : (contentPathLabel(content, canSeeFullPath) ?? '')
	);

	// 親の付け替えで見える範囲が広がるとき。公開範囲は書き換えないので、保存前に知らせる (→ docs/access.md「親が外れるときの公開範囲」)。
	let loosened = $derived(
		loosenedByReparent(
			content,
			{ visibility: form.visibility, parentId: form.parentIdValue },
			contentById
		)
	);

	// 親に指定できるのは group だけ。自分自身と子孫は循環になるので候補に出さない
	// (サーバーの `validate_parent` も拒む)。「作成者のみ」のグループは、その作成者のものの親にだけなれる。
	let parentCandidates = $derived(
		contents
			.filter((c) => c.type === 'group' && canHoldContentOf(c, content.createdBy))
			.filter((c) => !selfAndAncestors(c.id, contentById).some((a) => a.id === content.id))
			.map((c) => ({ id: c.id, label: ancestorPath(c.id, contentById) }))
	);

	/**
	 * 今の値を取り直し、変えた項目だけを残してフォームの土台にする。開いた後に別の人が変えた項目を戻さず、
	 * 確認の窓でも実際に保存する内容を見せるため。取れなければエラーを出して false を返す。
	 */
	async function syncWithLatest(part: ContentFormPart): Promise<boolean> {
		savingPart = part;
		try {
			const latest = await fetchFreshContent(content.id);
			if ('error' in latest) {
				errorDialog.showError(latest.error);
				return false;
			}
			({ content, contents } = latest);
			form.rebase(content, canSeeFullPath);
			if (!creatorDirty.dirty) {
				creatorId = String(content.createdBy ?? '');
				creatorDirty.markPristine();
			}
			return true;
		} catch {
			errorDialog.show(GENERIC_ERROR_MESSAGE());
			return false;
		} finally {
			savingPart = null;
		}
	}

	async function handleSubmit(e: SubmitEvent, part: ContentFormPart) {
		e.preventDefault();
		if (saving) return;
		if (!(await syncWithLatest(part))) {
			await resumeNavigationAfterSave();
			return;
		}
		// 公開範囲の切り替え (上の `$effect`) を、確認の前に済ませる。
		await tick();
		confirmingPart = part;
		if (part === 'common') {
			// 取り直す間に止めた移動は、そのまま保存するときだけ保存の後に続ける。確認で取り消した後の保存で、急に移らせないため。
			if (visibilityError !== null) {
				await resumeNavigationAfterSave();
				return;
			}
			if (loosened !== null) {
				await resumeNavigationAfterSave();
				loosenedNotice = loosened;
				confirmLoosenedOpen = true;
				return;
			}
		}
		await confirmRegisterOrSave();
	}

	async function confirmRegisterOrSave() {
		// 対象ファイル数と実効的な閲覧範囲を見せてから送る (→ docs/folders.md「登録前の確認」)。
		if (needsRegisterConfirm(confirmingPart)) {
			await resumeNavigationAfterSave();
			confirmLoosenedOpen = false;
			confirmRegisterOpen = true;
			return;
		}
		void confirmVisibilityOrSave();
	}

	/** 保存でパターンが変わるか。場所を変えるときは、登録の確認に任せる。 */
	function changesVisibleFiles(): boolean {
		if (confirmingPart !== 'specific' || content.type !== 'folder') return false;
		if (content.path !== form.path) return false;
		return (
			(content.includePatterns ?? null) !== form.normalizedIncludePatterns ||
			(content.excludePatterns ?? null) !== form.normalizedExcludePatterns
		);
	}

	// 見えるファイルが変わるときだけ、保存の前に知らせる (→ docs/folders.md「見せるものの絞り込み」)。
	async function confirmVisibilityOrSave() {
		if (saving) return;
		if (!changesVisibleFiles()) {
			void saveContent();
			return;
		}
		savingPart = confirmingPart;
		let preview: VisibilityPreview | null = null;
		try {
			const result = await client.POST('/api/v1/contents/{id}/visibility-preview', {
				params: { path: { id: content.id } },
				body: {
					includePatterns: form.normalizedIncludePatterns,
					excludePatterns: form.normalizedExcludePatterns
				}
			});
			// 正しくないパターンは保存もできないので、知らせる窓を挟まずに直してもらう。
			if (result.response.status === 422) {
				errorDialog.showError(result.error);
				await resumeNavigationAfterSave();
				return;
			}
			preview = result.data ?? null;
		} catch {
			// 数えられなくても保存は止めず、件数なしで知らせる。
		} finally {
			savingPart = null;
		}
		visibilityChange = preview;
		// 一部だけを数えたときは、増減が0でも、数えていない所で変わるかもしれない。
		if (preview !== null && !preview.truncated && preview.gained === 0 && preview.lost === 0) {
			void saveContent();
			return;
		}
		// 数える間に止めた移動は持ち越さない。確認で取り消した後の保存で、急に移ってしまうため。
		await resumeNavigationAfterSave();
		confirmVisibilityOpen = true;
	}

	/** 確認の窓を閉じる。処理中は開いたままにし、応答を受けて成否によらず閉じる (→ docs/ui.md「UI 全般」)。 */
	function closeConfirms() {
		confirmLoosenedOpen = false;
		confirmVisibilityOpen = false;
		confirmRegisterOpen = false;
	}

	async function saveCreator(): Promise<boolean> {
		const result = await client.PUT('/api/v1/contents/{id}/creator', {
			params: { path: { id: content.id } },
			body: { createdBy: Number(creatorId) }
		});
		if (!result.response.ok) {
			closeConfirms();
			errorDialog.showError(result.error);
			return false;
		}
		creatorDirty.markPristine();
		return true;
	}

	async function saveContent() {
		if (saving) return;
		const part = confirmingPart;
		savingPart = part;
		// 知らせには、押した保存ボタンの区画の見出しを出す。
		const section = (part === 'common' ? m.contents_edit_basic_title() : specificTitle) ?? '';

		try {
			// 場所を変えると索引が空になり、一覧の表示を使い始めたときは索引がまだ無いので、
			// 保存に続けてスキャンする (→ docs/archive.md「スキャン」)。パターンの変更は読むときに効くのでスキャンしない。
			const rescansAfterSave =
				part === 'specific' &&
				form.partDirty('specific') &&
				content.type === 'folder' &&
				form.listView &&
				(content.path !== form.path || !content.listView);
			// 「作成者のみ」のグループは中身と作成者が揃っている必要があるので、そこから外すときは公開範囲を先に保存する。
			const creatorLast = content.visibility === 'private' && form.visibility !== 'private';
			if (part === 'common' && creatorChanged && !creatorLast && !(await saveCreator())) return;
			if (form.partDirty(part)) {
				const result = await form.replacePart(content.id, part, content);
				if (!result.response.ok || !result.data) {
					closeConfirms();
					errorDialog.showError(result.error);
					// 作成者だけ保存できていることがあるので、見出しと一覧は取り直す。
					await refreshAll();
					return;
				}
				form.loadPart(result.data, canSeeFullPath, part);
			}
			if (part === 'common' && creatorChanged && creatorLast && !(await saveCreator())) {
				// 公開範囲は保存できているので、見出しと一覧は取り直す。
				await refreshAll();
				return;
			}
			if (rescansAfterSave) {
				// 続くスキャンの進み具合と中止は、登録の確認の窓か、区画の中に出す。
				confirmVisibilityOpen = false;
				const scan = await rescan.runAfterSave(content.id, (message) => (scanProgress = message));
				closeConfirms();
				if (scan.ok) {
					toast.success(
						scan.result.cancelled
							? m.contents_edit_saved_scan_cancelled_toast({ section })
							: m.contents_edit_saved_scanned_toast({
									section,
									total: formatNumber(scan.result.total)
								})
					);
				} else {
					errorDialog.show(
						scan.retryable
							? m.contents_edit_scan_failed({ section, reason: scan.message })
							: m.contents_edit_scan_blocked({ section, reason: scan.message }),
						m.archive_scan_failed_title()
					);
				}
			} else {
				closeConfirms();
				toast.success(m.common_section_saved_toast({ section }));
			}
			// 見出しのタイトルと、公開範囲の判定に使う一覧を取り直す。
			await refreshAll();
		} catch {
			closeConfirms();
			errorDialog.show(GENERIC_ERROR_MESSAGE());
		} finally {
			savingPart = null;
			closeConfirms();
			await resumeNavigationAfterSave();
		}
	}

	// 保存していない変更を、別の画面へ移って失わないようにする。
	const leaveGuard = new LeaveGuard(
		() => dirty,
		() => saving
	);

	async function resumeNavigationAfterSave() {
		// 保存に失敗して変更が残っていれば移らない。エラーダイアログに確認を重ねないため。
		// 保存はできてもスキャンだけが失敗したときも、再スキャンの案内を読ませるために留まる。
		await leaveGuard.resumeAfterSave(() => dirty || errorDialog.open);
	}

	function discardChanges() {
		form.markPristine();
		creatorDirty.markPristine();
	}
</script>

{#snippet partForm(part: ContentFormPart, title: string)}
	<form
		onsubmit={(e) => handleSubmit(e, part)}
		aria-labelledby="{part}-section-heading"
		class={sectionCardClass}
	>
		<h2 id="{part}-section-heading" class={sectionHeadingClass}>{title}</h2>
		<ContentForm
			{form}
			variant="edit"
			{part}
			{parentCandidates}
			{visibilityOptions}
			{visibilityError}
			{visibilityNote}
			onchoosepath={() => (dirPickerOpen = true)}
		/>
		{#if part === 'common' && canChangeCreator}
			<Field.Field>
				<Field.FieldLabel for="content-creator">{m.contents_form_creator_label()}</Field.FieldLabel>
				<Select.Root type="single" bind:value={creatorId}>
					<Select.Trigger
						id="content-creator"
						class="w-full"
						aria-label={m.common_select_value_label({
							label: m.contents_form_creator_label(),
							value: creatorSelectLabel(creatorId)
						})}
					>
						{creatorSelectLabel(creatorId)}
					</Select.Trigger>
					<Select.Content>
						{#each data.users as user (user.id)}
							<Select.Item value={String(user.id)}>{user.username}</Select.Item>
						{/each}
					</Select.Content>
				</Select.Root>
			</Field.Field>
		{/if}
		<div class="flex flex-wrap items-center gap-x-3 gap-y-1">
			<!-- パスはテキスト入力ではないため、required では未選択を防げない。 -->
			<LoadingButton
				type="submit"
				loading={savingPart === part}
				disabled={
					saving ||
					!partDirty(part) ||
					(part === 'specific' && isPathContentType(form.type) && form.path === '') ||
					(part === 'common' && visibilityError !== null)
				}
			>
				{m.action_save()}
			</LoadingButton>
			<!-- 確認の窓を通らずに始めたスキャン (一覧の表示を使い始めたとき) は、ボタンの横に進み具合を出す。 -->
			{#if part === 'specific' && scanProgress && !confirmRegisterOpen}
				<ScanProgress message={scanProgress} oncancel={() => cancelScan(content.id)} />
			{/if}
		</div>
	</form>
{/snippet}

<div class={adminPageClass}>
	<!-- どの種類も、基本情報と種類ごとの項目を区画に分け、石垣に並べる (→ docs/ui.md「編集ページの区画」)。 -->
	<div class={sectionGridClass} {@attach masonry}>
		{@render partForm('common', m.contents_edit_basic_title())}
		{#if specificTitle !== null}
			{@render partForm('specific', specificTitle)}
		{/if}
	</div>
	<DeleteSection notes={deleteNotes} onclick={() => (deletingContent = content)} />
</div>

<!-- 消したものの編集ページには戻れないので、戻り先へ移る。 -->
<ContentDeleteDialog
	bind:content={deletingContent}
	{contents}
	{contentById}
	ondeleted={() =>
		gotoWithoutLeaveConfirm(contentEditBack(page.data.user, content, contentById).href)
	}
/>

<DirPicker
	bind:open={dirPickerOpen}
	initialPath={content.type === 'shortcut' ? parentPath(form.path) : form.path}
	mode={content.type === 'shortcut' ? 'file' : 'dir'}
	onselect={(path, label, isFile) => form.choosePath(path, label, isFile)}
/>

<ConfirmRegister
	bind:open={confirmRegisterOpen}
	contentType={confirmSpecific ? form.kind : contentKind(content)}
	path={confirmSpecific ? form.path : (content.path ?? '')}
	pathLabel={confirmPathLabel}
	visibility={confirmVisibility}
	includePatterns={
		(confirmSpecific ? form.normalizedIncludePatterns : content.includePatterns) ?? undefined
	}
	excludePatterns={
		(confirmSpecific ? form.normalizedExcludePatterns : content.excludePatterns) ?? undefined
	}
	listView={confirmSpecific ? form.listView : content.listView}
	editing
	countOptional={!confirmSpecific}
	{saving}
	progress={scanProgress}
	oncancelscan={() => cancelScan(content.id)}
	onconfirm={saveContent}
/>

<ConfirmDialog
	bind:open={confirmLoosenedOpen}
	title={m.contents_edit_loosened_title()}
	busy={saving}
	confirmLabel={m.action_save()}
	confirmVariant="default"
	onconfirm={confirmRegisterOrSave}
>
	{#if loosenedNotice !== null}
		{m.contents_edit_loosened_description({
			before: visibilityLabel(loosenedNotice.before),
			after: visibilityLabel(loosenedNotice.after)
		})}
	{/if}
</ConfirmDialog>

<ConfirmDialog
	bind:open={confirmVisibilityOpen}
	title={m.contents_edit_visibility_change_title()}
	busy={saving}
	confirmLabel={m.action_save()}
	confirmVariant="default"
	onconfirm={saveContent}
>
	{#if visibilityChange === null}
		{m.contents_edit_visibility_change_unknown()}
	{:else}
		{#each visibilityChangeCounts(visibilityChange) as line (line)}
			<span class="block">{line}</span>
		{/each}
		{#if visibilityChange.truncated}
			<span class="mt-2 block">{m.contents_edit_visibility_change_truncated()}</span>
		{/if}
	{/if}
</ConfirmDialog>

<LeaveConfirmDialog guard={leaveGuard} ondiscard={discardChanges} />

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
