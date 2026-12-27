<script lang="ts">
	import WithTooltip from '#lib/components/with-tooltip.svelte';
	import { untrack } from 'svelte';
	import { refreshAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { client } from '#lib/api/client.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { FormDirtyState } from '#lib/form-dirty.svelte.ts';
	import { keepLast } from '#lib/keep-last.svelte.ts';
	import { formatNumber } from '#lib/format.ts';
	import { gotoWithoutLeaveConfirm } from '#lib/leave-confirm.ts';
	import { SectionSaveState } from '#lib/section-save.svelte.ts';
	import { masonry } from '#lib/masonry.ts';
	import {
		sectionHeadingClass,
		adminPageClass,
		editPageHeaderClass,
		editPageHeadingRowClass,
		pageHeadingInRowClass,
		sectionCardClass,
		sectionGridClass
	} from '#lib/page-layout.ts';
	import { pageTitle } from '#lib/page-title.ts';
	import * as m from '#lib/paraglide/messages.js';
	import {
		type AccessException,
		addException,
		exceptionCandidates,
		visibleExceptions
	} from '#lib/root-access.ts';
	import { canAddRoots } from '#lib/root-location.ts';
	import { pickRootFolder } from '#lib/root-picker.ts';
	import { ACCESS_CHOICES, shareAccessLabel } from '#lib/share-ops.ts';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import { Button, buttonVariants } from '#lib/components/ui/button/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { Switch } from '#lib/components/ui/switch/index.ts';
	import * as Select from '#lib/components/ui/select/index.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import LeaveConfirmDialog from '#lib/components/leave-confirm-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import LoadingLabel from '#lib/components/loading-label.svelte';
	import PatternField from '#lib/components/pattern-field.svelte';
	import RootDeleteDialog from '#lib/components/root-delete-dialog.svelte';
	import RowActionsMenu from '#lib/components/row-actions-menu.svelte';
	import DeleteSection from '#lib/components/delete-section.svelte';
	import BookOpenIcon from '@lucide/svelte/icons/book-open';
	import XIcon from '@lucide/svelte/icons/x';
	import BackLink from '#lib/components/back-link.svelte';
	import RootWarnings from '#lib/components/root-warnings.svelte';
	import { listItemClass } from '#lib/list-row.ts';
	import type { components } from '#lib/api/schema.js';
	import type { PageProps } from './$types';

	type Root = components['schemas']['RootResponse'];
	type ShareAccess = components['schemas']['ShareAccess'];
	/** 保存ボタンを持つ区画。場所と表示しないものは窓で確定したらすぐ変えるので、保存ボタンを持たない。 */
	type Part = 'name' | 'access';

	let { data }: PageProps = $props();

	let root = $derived(data.root);
	// サーバーの PC から開いたときだけ、場所を選び直せ (OS のフォルダー選択の窓を使うため。→ docs/folders.md「選び方」)、
	// 表示しないものを変えられる (見える範囲を広げられるため。→ docs/folders.md「登録と削除」)。
	let onServerPc = $derived(canAddRoots(page.url.hostname, page.data.user));

	// 区画ごとに保存する (→ docs/ui.md「編集ページの区画」)。保存した後は応答の値で入れ直すので、読み込みは初回だけでよい。
	let name = $state(untrack(() => data.root.name));
	const nameForm = new FormDirtyState(() => ({ name }));
	nameForm.markPristine();

	let editorAccess = $state<ShareAccess>(untrack(() => data.root.editorAccess));
	let exceptions = $state<AccessException[]>(untrack(() => data.root.userAccess));
	let exceptionRows = $derived(visibleExceptions(exceptions, data.users));
	let candidates = $derived(exceptionCandidates(data.users, exceptions));
	const accessForm = new FormDirtyState(() => ({ editorAccess, exceptions }));
	accessForm.markPristine();

	let excludePatterns = $state(untrack(() => data.root.excludePatterns));

	let onHome = $state(untrack(() => data.root.onHome));
	let switchingHome = $state(false);

	let picking = $state(false);
	let deletingRoot = $state<Root | null>(null);
	/** 確認を出している、選び直した先のパス。 */
	let movingTo = $state<string | null>(null);
	const shownMovingTo = keepLast(() => movingTo);
	let moving = $state(false);
	const errorDialog = new ErrorDialogState();

	const sections = new SectionSaveState<Part>([nameForm, accessForm], errorDialog);

	function setExceptionAccess(target: AccessException, access: string) {
		exceptions = exceptions.map((exception) =>
			exception.userId === target.userId
				? { ...exception, access: access as ShareAccess }
				: exception
		);
	}

	function removeException(target: AccessException) {
		exceptions = exceptions.filter((exception) => exception.userId !== target.userId);
	}

	async function handleNameSubmit(event: SubmitEvent) {
		event.preventDefault();
		if (name.trim() === '') return;
		await sections.save('name', m.admin_roots_name_label(), async () => {
			// 失敗したら値を残す。名前が重なったときに、入れ直せるようにする。
			const result = await errorDialog.attempt(() =>
				client.PUT('/api/v1/admin/roots/{id}', {
					params: { path: { id: root.id } },
					body: { name }
				})
			);
			if (result?.data) {
				// サーバーが前後の空白を落とすので、保存された値で入れ直す。
				name = result.data.name;
				nameForm.markPristine();
				return true;
			}
			return false;
		});
	}

	async function handleAccessSubmit(event: SubmitEvent) {
		event.preventDefault();
		await sections.save('access', m.admin_roots_edit_access_title(), async () => {
			const result = await errorDialog.attempt(() =>
				client.PUT('/api/v1/admin/roots/{id}/access', {
					params: { path: { id: root.id } },
					body: {
						editorAccess,
						users: exceptions.map(({ userId, access }) => ({ userId, access }))
					}
				})
			);
			if (result?.data) {
				editorAccess = result.data.editorAccess;
				exceptions = result.data.userAccess;
				accessForm.markPristine();
				return true;
			}
			return false;
		});
	}

	// 区画に保存ボタンを置かず、窓の「保存」で保存する。
	async function saveExclude(patterns: string) {
		const result = await client.PUT('/api/v1/admin/roots/{id}/exclude', {
			params: { path: { id: root.id } },
			body: { excludePatterns: patterns }
		});
		// サーバーが空の行と前後の空白を落とすので、保存された値で入れ直す。
		if (result.data) excludePatterns = result.data.excludePatterns;
		return result;
	}

	// 保存ボタンを置かず、切り替えたらすぐ送る。失敗したら元の向きのまま残る。
	async function setOnHome(value: boolean) {
		if (switchingHome) return;
		switchingHome = true;
		try {
			const result = await errorDialog.attempt(() =>
				client.PUT('/api/v1/admin/roots/{id}/home', {
					params: { path: { id: root.id } },
					body: { onHome: value }
				})
			);
			if (result?.data) onHome = result.data.onHome;
		} finally {
			switchingHome = false;
		}
	}

	// 追加と同じ OS の窓で選び直す。違うフォルダーなら、中のコンテンツも移るので確かめてから変える。
	// 同じフォルダーなら場所は変えない。起動したときに許可を戻せていなければ、ここで戻す (macOS → docs/shares.md「共有の場所の選び直し」)。
	async function handlePick() {
		if (picking) return;
		picking = true;
		try {
			const path = await pickRootFolder(errorDialog);
			if (path == null) return;
			// 場所は画面のまま変わらないので、知らせは出さない。
			if (path === root.path) {
				await move(path);
				return;
			}
			movingTo = path;
		} finally {
			picking = false;
		}
	}

	async function move(path: string): Promise<boolean> {
		const result = await errorDialog.attempt(
			() =>
				client.PUT('/api/v1/admin/roots/{id}/path', {
					params: { path: { id: root.id } },
					body: { path }
				}),
			() => refreshAll()
		);
		return result !== null;
	}

	async function confirmMove() {
		if (movingTo === null || moving) return;
		moving = true;
		try {
			await move(movingTo);
		} finally {
			moving = false;
			// 成否によらず閉じる。失敗の理由はエラーダイアログに出る。
			movingTo = null;
		}
	}
</script>

<svelte:head>
	<title>{pageTitle(root.name)}</title>
</svelte:head>

<div class={editPageHeaderClass}>
	<BackLink href={resolve('admin/roots')} label={m.admin_roots_nav_title()} />

	<!-- 削除は、ほかの編集ページと同じく最後の「削除」の区画に置く (→ docs/ui.md「編集ページの区画」)。 -->
	<div class={editPageHeadingRowClass}>
		<h1 class={pageHeadingInRowClass}>{root.name}</h1>
		<Button
			class="max-sm:hidden"
			variant="outline"
			size="sm"
			href={resolve('/shares/[id]', { id: String(root.id) })}
		>
			{m.contents_menu_view()}
		</Button>
		<div class="sm:hidden">
			<RowActionsMenu name={root.name}>
				<DropdownMenu.Item>
					{#snippet child({ props })}
						<a href={resolve('/shares/[id]', { id: String(root.id) })} {...props}>
							<BookOpenIcon />{m.contents_menu_view()}
						</a>
					{/snippet}
				</DropdownMenu.Item>
			</RowActionsMenu>
		</div>
	</div>
	<p class="text-sm text-muted-foreground">
		{m.admin_roots_content_count({ count: formatNumber(root.contentCount) })}
	</p>
	<!-- 一覧の行と同じ知らせを、ここでも見出しの下に出す。 -->
	<RootWarnings status={root.status} size="sm" />
</div>

<div class={adminPageClass}>
	<!-- 場所・名前・権限・表示しないものを区画に分け、コンテンツの編集ページと同じ石垣に並べる (→ docs/ui.md「編集ページの区画」)。 -->
	<div class={sectionGridClass} {@attach masonry}>
		<section aria-labelledby="location-section-heading" class={sectionCardClass}>
			<h2 id="location-section-heading" class={sectionHeadingClass}>
				{m.admin_roots_edit_location_title()}
			</h2>
			<!-- パスは区切り以外に折り返せる場所が無いので、どこでも折り返す。 -->
			<p class="text-sm wrap-anywhere" data-testid="root-path">{root.path}</p>
			{#if onServerPc}
				<div class="flex flex-col items-start gap-2">
					<LoadingButton variant="outline" loading={picking} disabled={moving} onclick={handlePick}>
						{m.admin_roots_edit_repick_button()}
					</LoadingButton>
				</div>
			{:else}
				<p class="text-sm text-muted-foreground">{m.admin_roots_edit_location_local_only()}</p>
			{/if}
		</section>

		<form
			onsubmit={handleNameSubmit}
			aria-labelledby="name-section-heading"
			class={sectionCardClass}
		>
			<!-- 区画の欄は名前だけなので、見出しを欄のラベルにして同じ語を2度出さない。 -->
			<h2 id="name-section-heading">
				<Field.FieldLabel for="root-name" required class={sectionHeadingClass}>
					{m.admin_roots_name_label()}
				</Field.FieldLabel>
			</h2>
			<Input id="root-name" autocomplete="off" bind:value={name} required />
			<div>
				<LoadingButton
					type="submit"
					loading={sections.savingPart === 'name'}
					disabled={sections.saving || !nameForm.dirty || name.trim() === ''}
				>
					{m.action_save()}
				</LoadingButton>
			</div>
		</form>

		<section aria-labelledby="on-home-section-heading" class={sectionCardClass}>
			<Field.Field orientation="horizontal" data-disabled={switchingHome}>
				<!-- 区画の欄はスイッチだけなので、見出しを欄のラベルにして同じ語を2度出さない。 -->
				<h2 id="on-home-section-heading" class="flex-1">
					<Field.FieldLabel for="root-on-home" class={sectionHeadingClass}>
						{m.admin_roots_on_home_label()}
					</Field.FieldLabel>
				</h2>
				<Switch
					id="root-on-home"
					bind:checked={() => onHome, (value) => setOnHome(value)}
					disabled={switchingHome}
				/>
			</Field.Field>
		</section>

		<!-- 管理者はどの共有でもすべての操作ができるので、選べるのは一般ユーザーの権限だけ (→ docs/shares.md「できること」)。 -->
		<form
			onsubmit={handleAccessSubmit}
			aria-labelledby="access-section-heading"
			class={sectionCardClass}
		>
			<h2 id="access-section-heading" class={sectionHeadingClass}>
				{m.admin_roots_edit_access_title()}
			</h2>
			<Field.Field>
				<Field.FieldLabel for="root-access-default">
					{m.admin_roots_access_default_label()}
				</Field.FieldLabel>
				<!-- Field の中では欄が幅いっぱいに伸びるので、選択肢の長さに合わせた幅の箱で包む。 -->
				<div class="w-48">
					<Select.Root
						type="single"
						bind:value={() => editorAccess, (value) => (editorAccess = value as ShareAccess)}
					>
						<Select.Trigger
							id="root-access-default"
							aria-label={m.common_select_value_label({
								label: m.admin_roots_access_default_label(),
								value: shareAccessLabel(editorAccess)
							})}
						>
							{shareAccessLabel(editorAccess)}
						</Select.Trigger>
						<Select.Content>
							{#each ACCESS_CHOICES as access (access)}
								<Select.Item value={access}>{shareAccessLabel(access)}</Select.Item>
							{/each}
						</Select.Content>
					</Select.Root>
				</div>
			</Field.Field>
			<div class="flex flex-col gap-2">
				<p class="text-sm font-medium">{m.admin_roots_access_users_label()}</p>
				{#if exceptionRows.length === 0 && candidates.length > 0}
					<p class="text-sm text-muted-foreground">{m.admin_roots_access_no_exceptions()}</p>
				{:else if exceptionRows.length > 0}
					<ul class="flex flex-col">
						{#each exceptionRows as exception (exception.userId)}
							<li class={[listItemClass, 'flex min-h-11 items-center gap-3 py-1']}>
								<span class="min-w-0 flex-1 text-sm wrap-anywhere">{exception.username}</span>
								<Select.Root
									type="single"
									bind:value={
										() => exception.access, (value) => setExceptionAccess(exception, value)
									}
								>
									<Select.Trigger
										class="w-40 shrink-0"
										aria-label={m.admin_roots_access_user_select({
											username: exception.username,
											access: shareAccessLabel(exception.access)
										})}
									>
										{shareAccessLabel(exception.access)}
									</Select.Trigger>
									<Select.Content>
										{#each ACCESS_CHOICES as access (access)}
											<Select.Item value={access}>{shareAccessLabel(access)}</Select.Item>
										{/each}
									</Select.Content>
								</Select.Root>
								<WithTooltip label={m.admin_roots_access_remove_tooltip()}>
									{#snippet child({ props })}
										<Button
											{...props}
											type="button"
											variant="ghost"
											size="icon"
											class="-mx-1.5 size-11 shrink-0 text-muted-foreground"
											aria-label={m.admin_roots_access_remove({ username: exception.username })}
											onclick={() => removeException(exception)}
										>
											<XIcon class="size-4" />
										</Button>
									{/snippet}
								</WithTooltip>
							</li>
						{/each}
					</ul>
				{/if}
				<!-- 候補を選ぶと行が増え、権限はその行で選ぶ。足せる人がいなければ出さない。 -->
				{#if candidates.length > 0}
					<DropdownMenu.Root>
						<DropdownMenu.Trigger
							class={[buttonVariants({ variant: 'outline' }), 'mt-2 self-start']}
						>
							{m.admin_roots_access_add_button()}
						</DropdownMenu.Trigger>
						<DropdownMenu.Content align="start">
							{#each candidates as user (user.id)}
								<DropdownMenu.Item
									onSelect={() => (exceptions = addException(exceptions, user, editorAccess))}
								>
									{user.username}
								</DropdownMenu.Item>
							{/each}
						</DropdownMenu.Content>
					</DropdownMenu.Root>
				{/if}
				{#if data.users === null}
					<p class="text-sm text-muted-foreground">{m.admin_roots_access_users_failed()}</p>
				{:else if candidates.length === 0 && exceptionRows.length === 0}
					<p class="text-sm text-muted-foreground">{m.admin_roots_access_no_candidates()}</p>
				{/if}
			</div>
			<div>
				<LoadingButton
					type="submit"
					loading={sections.savingPart === 'access'}
					disabled={sections.saving || !accessForm.dirty}
				>
					{m.action_save()}
				</LoadingButton>
			</div>
		</form>

		<!-- 見える範囲を広げられるので、共有の追加と同じくサーバーの PC から開いたときだけ変えられる (→ docs/folders.md「登録と削除」)。 -->
		<section aria-labelledby="exclude-section-heading" class={sectionCardClass}>
			<!-- 区画の欄はパターンだけなので、欄の名前を見出しにして同じ語を2度出さない。 -->
			<PatternField
				headingId="exclude-section-heading"
				label={m.not_shown_title()}
				help={m.admin_roots_exclude_help()}
				emptyText={m.common_none()}
				readonly={!onServerPc}
				value={excludePatterns}
				onsave={saveExclude}
			/>
			{#if !onServerPc}
				<p class="text-sm text-muted-foreground">{m.not_shown_local_only()}</p>
			{/if}
		</section>
	</div>
	<DeleteSection
		notes={[m.admin_roots_delete_section_note()]}
		onclick={() => (deletingRoot = root)}
	/>
</div>

<!-- 場所を変えると、中のコンテンツの登録先も移る。窓で選んだ後に、移る先と件数を見せてから変える。 -->
<AlertDialog.Root
	bind:open={
		() => movingTo !== null,
		(open) => {
			if (!open && !moving) movingTo = null;
		}
	}
>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.admin_roots_edit_move_confirm_title()}</AlertDialog.Title>
			<AlertDialog.Description>
				{m.admin_roots_edit_move_confirm_description({ name: root.name })}
				<span class="my-1 block text-xs wrap-anywhere">{shownMovingTo.value ?? ''}</span>
				{#if root.contentCount > 0}
					{m.admin_roots_edit_move_confirm_contents_note({
						count: formatNumber(root.contentCount)
					})}
				{/if}
			</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel disabled={moving}>{m.action_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action class="relative" disabled={moving} onclick={confirmMove}>
				<LoadingLabel loading={moving}>{m.admin_roots_edit_move_confirm_button()}</LoadingLabel>
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<!-- 消した共有の編集ページには戻れないので、一覧へ移る。消したものの変更は保存しようがないので、離れるときの確認は出さない。 -->
<RootDeleteDialog
	bind:root={deletingRoot}
	ondeleted={() => gotoWithoutLeaveConfirm(resolve('admin/roots'))}
/>

<LeaveConfirmDialog guard={sections.leaveGuard} ondiscard={() => sections.discard()} />

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
