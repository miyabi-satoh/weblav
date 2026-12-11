<script lang="ts">
	import { untrack } from 'svelte';
	import { toast } from 'svelte-sonner';
	import { refreshAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { client } from '#lib/api/client.ts';
	import { ErrorDialogState } from '#lib/error-dialog-state.svelte.ts';
	import { dialogFormClass } from '#lib/dialog-form.ts';
	import { FormDirtyState } from '#lib/form-dirty.svelte.ts';
	import { RecoveryCodeCreate } from '#lib/recovery-code-create.svelte.ts';
	import { formatDate } from '#lib/format.ts';
	import { SectionSaveState } from '#lib/section-save.svelte.ts';
	import { masonry } from '#lib/masonry.ts';
	import { gotoWithoutLeaveConfirm } from '#lib/leave-confirm.ts';
	import { nowPlaying } from '#lib/now-playing.svelte.ts';
	import {
		adminPageClass,
		adminPageHeaderClass,
		pageHeadingTextClass,
		sectionCardClass,
		sectionGridClass
	} from '#lib/page-layout.ts';
	import { pageTitle } from '#lib/page-title.ts';
	import * as m from '#lib/paraglide/messages.js';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import ErrorDialog from '#lib/components/error-dialog.svelte';
	import ConfirmDialog from '#lib/components/confirm-dialog.svelte';
	import DeleteSection from '#lib/components/delete-section.svelte';
	import LeaveConfirmDialog from '#lib/components/leave-confirm-dialog.svelte';
	import LoadingButton from '#lib/components/loading-button.svelte';
	import PasswordInput from '#lib/components/password-input.svelte';
	import PasswordMinLengthHint from '#lib/components/password-min-length-hint.svelte';
	import RecoveryCodeDialog from '#lib/components/recovery-code-dialog.svelte';
	import type { PageProps } from './$types';

	/**
	 * 自分のアカウント (→ docs/ui.md「アカウントのページ」)。区画でじかに直し、確定したときに
	 * サーバーが求めればパスワードを聞く (→ `#lib/password-confirmation.svelte.ts`)。
	 */
	type Part = 'username' | 'password';

	let { data }: PageProps = $props();
	let me = $derived(data.me);
	let ownerWindow = $derived(me.isOwner && me.windowSession);

	let username = $state(untrack(() => data.me.username));
	const usernameForm = new FormDirtyState(() => ({ username }));
	usernameForm.markPristine();

	let newPassword = $state('');
	let newPasswordConfirm = $state('');
	let mismatch = $state(false);
	const passwordForm = new FormDirtyState(() => ({ newPassword, newPasswordConfirm }));
	passwordForm.markPristine();

	const errorDialog = new ErrorDialogState();
	const sections = new SectionSaveState<Part>([usernameForm, passwordForm], errorDialog);

	async function handleUsernameSubmit(event: SubmitEvent) {
		event.preventDefault();
		if (username.trim() === '') return;
		await sections.save(
			'username',
			ownerWindow ? m.account_owner_username_label() : m.common_username_label(),
			async () => {
				const result = await errorDialog.attempt(() =>
					client.PUT('/api/v1/auth/username', { body: { username } })
				);
				if (result === null) return false;
				// サーバーが前後の空白を落とすので、そろえて保存したことにする。見出しの名前は取り直しで変わる。
				username = username.trim();
				usernameForm.markPristine();
				return true;
			}
		);
	}

	async function handlePasswordSubmit(event: SubmitEvent) {
		event.preventDefault();
		if (newPassword !== newPasswordConfirm) {
			mismatch = true;
			return;
		}
		mismatch = false;
		await sections.save(
			'password',
			ownerWindow ? m.account_owner_password_heading() : m.account_password_heading(),
			async () => {
				const result = await errorDialog.attempt(() =>
					ownerWindow
						? client.PUT('/api/v1/auth/owner-password', { body: { newPassword } })
						: client.PUT('/api/v1/auth/password', { body: { newPassword } })
				);
				if (result === null) return false;
				newPassword = '';
				newPasswordConfirm = '';
				passwordForm.markPristine();
				return true;
			}
		);
	}

	// リカバリコード。作り直すと前のものは使えなくなるので、持っているときだけ先に確かめる。
	const recoveryCode = new RecoveryCodeCreate(errorDialog);
	let replaceConfirmOpen = $state(false);

	function createRecoveryCode() {
		if (recoveryCode.creating) return;
		replaceConfirmOpen = false;
		void recoveryCode.create();
	}

	function handleRecoveryCodeClick() {
		if (me.hasRecoveryCode) replaceConfirmOpen = true;
		else createRecoveryCode();
	}

	// このコンピューターのユーザーのパスワードを変える窓。設定済みのときは区画に欄を出さず、
	// 状態と操作だけにする (未設定のときの設定と見分けやすくするため)。
	let changeOpen = $state(false);
	let changePassword = $state('');
	let changePasswordConfirm = $state('');
	let changing = $state(false);
	let changeMismatch = $state(false);
	const changeForm = new FormDirtyState(() => ({
		password: changePassword,
		passwordConfirm: changePasswordConfirm
	}));

	function openChangeDialog() {
		changeMismatch = false;
		changePassword = '';
		changePasswordConfirm = '';
		changeForm.markPristine();
		changeOpen = true;
	}

	async function handleChangeSubmit(event: SubmitEvent) {
		event.preventDefault();
		if (changing) return;
		if (changePassword !== changePasswordConfirm) {
			changeMismatch = true;
			return;
		}
		changeMismatch = false;
		changing = true;
		const done = await errorDialog.attempt(() =>
			client.PUT('/api/v1/auth/owner-password', { body: { newPassword: changePassword } })
		);
		changing = false;
		if (done === null) return;
		changePassword = '';
		changePasswordConfirm = '';
		changeForm.markPristine();
		changeOpen = false;
		// 窓を閉じて終わり、画面には何も変わらないので知らせる (→ docs/ui.md「UI 全般」のトースト)。
		toast.success(m.account_owner_password_change_done_toast());
	}

	let removePasswordOpen = $state(false);
	let removingPassword = $state(false);
	async function removeOwnerPassword() {
		if (removingPassword) return;
		removingPassword = true;
		try {
			const result = await errorDialog.attempt(() => client.DELETE('/api/v1/auth/owner-password'));
			if (result !== null) await refreshAll();
		} finally {
			removePasswordOpen = false;
			removingPassword = false;
		}
	}

	let deleteOpen = $state(false);
	let deleting = $state(false);
	async function handleDelete() {
		if (deleting) return;
		deleting = true;
		try {
			await errorDialog.attempt(
				() => client.DELETE('/api/v1/auth/account'),
				async () => {
					// ログアウトと同じく、再生を止めてトップへ移り、ログインしていない形で取り直す
					// (→ routes/+layout.svelte の `logout`)。保存していない入力は、消したアカウントのものなので聞かない。
					nowPlaying.stop();
					await gotoWithoutLeaveConfirm(resolve('/'));
					await refreshAll();
				}
			);
		} finally {
			deleteOpen = false;
			deleting = false;
		}
	}
</script>

<svelte:head>
	<title>{pageTitle(ownerWindow ? m.account_owner_title() : m.account_title())}</title>
</svelte:head>

<div class={adminPageClass}>
	<div class={adminPageHeaderClass}>
		<h1 class={pageHeadingTextClass}>
			{ownerWindow ? m.account_owner_title() : m.account_title()}
		</h1>
	</div>
	<div class={sectionGridClass} {@attach masonry}>
		<form
			onsubmit={handleUsernameSubmit}
			aria-labelledby="account-username-heading"
			class={sectionCardClass}
		>
			<!-- 区画の欄はユーザー名だけなので、見出しを欄のラベルにして同じ語を2度出さない (ユーザーの編集ページと同じ)。 -->
			<h2 id="account-username-heading">
				<Field.FieldLabel for="account-username" required class="text-base font-semibold">
					{ownerWindow ? m.account_owner_username_label() : m.common_username_label()}
				</Field.FieldLabel>
			</h2>
			<Input
				id="account-username"
				autocomplete="username"
				bind:value={username}
				required
				aria-describedby={ownerWindow ? 'account-username-description' : undefined}
			/>
			{#if ownerWindow}
				<Field.FieldDescription id="account-username-description">
					{m.account_owner_username_description()}
				</Field.FieldDescription>
			{/if}
			<div>
				<LoadingButton
					type="submit"
					loading={sections.savingPart === 'username'}
					disabled={sections.saving || !usernameForm.dirty || username.trim() === ''}
				>
					{m.action_save()}
				</LoadingButton>
			</div>
		</form>

		{#if ownerWindow && me.hasPassword}
			<section aria-labelledby="account-password-heading" class={sectionCardClass}>
				<h2 id="account-password-heading" class="text-base font-semibold">
					{m.account_owner_password_heading()}
				</h2>
				<p class="text-sm">{m.account_owner_password_set()}</p>
				<div class="flex flex-wrap gap-2">
					<Button type="button" variant="outline" onclick={openChangeDialog}>
						{m.account_owner_password_change_button()}
					</Button>
					<Button type="button" variant="outline" onclick={() => (removePasswordOpen = true)}>
						{m.account_owner_password_remove_button()}
					</Button>
				</div>
			</section>
		{:else}
			<form
				onsubmit={handlePasswordSubmit}
				aria-labelledby="account-password-heading"
				class={sectionCardClass}
			>
				<h2 id="account-password-heading" class="text-base font-semibold">
					{ownerWindow ? m.account_owner_password_heading() : m.account_password_heading()}
				</h2>
				{#if ownerWindow}
					<p class="text-sm">{m.account_owner_password_description()}</p>
				{/if}
				<!-- パスワードマネージャーが新しいパスワードを結び付けられるよう、見えないユーザー名を添える。 -->
				<input
					type="text"
					class="sr-only"
					autocomplete="username"
					value={me.username}
					readonly
					tabindex="-1"
					aria-hidden="true"
				/>
				<Field.FieldGroup>
					<Field.Field>
						<Field.FieldLabel for="account-new-password" required>
							{m.common_new_password_label()}
						</Field.FieldLabel>
						<PasswordInput
							id="account-new-password"
							autocomplete="new-password"
							bind:value={newPassword}
							required
						/>
						<PasswordMinLengthHint />
					</Field.Field>
					<Field.Field data-invalid={mismatch}>
						<Field.FieldLabel for="account-new-password-confirm" required>
							{m.common_new_password_confirm_label()}
						</Field.FieldLabel>
						<PasswordInput
							id="account-new-password-confirm"
							autocomplete="new-password"
							aria-invalid={mismatch}
							bind:value={newPasswordConfirm}
							required
						/>
						{#if mismatch}
							<Field.FieldError>{m.common_password_mismatch()}</Field.FieldError>
						{/if}
					</Field.Field>
				</Field.FieldGroup>
				<div>
					<LoadingButton
						type="submit"
						loading={sections.savingPart === 'password'}
						disabled={sections.saving || newPassword === '' || newPasswordConfirm === ''}
					>
						{ownerWindow ? m.account_owner_password_set_button() : m.action_save()}
					</LoadingButton>
				</div>
			</form>
		{/if}

		{#if !me.isOwner}
			<section aria-labelledby="account-recovery-heading" class={sectionCardClass}>
				<h2 id="account-recovery-heading" class="text-base font-semibold">
					{m.recovery_code_label()}
				</h2>
				<p class="text-sm">
					{#if me.recoveryCodeCreatedAt}
						{m.account_recovery_code_created_on({ date: formatDate(me.recoveryCodeCreatedAt) })}
					{:else}
						{m.account_recovery_code_missing()}
					{/if}
				</p>
				<div>
					<LoadingButton
						variant="outline"
						loading={recoveryCode.creating}
						onclick={handleRecoveryCodeClick}
					>
						{me.hasRecoveryCode
							? m.account_recovery_code_replace_button()
							: m.account_recovery_code_create_button()}
					</LoadingButton>
				</div>
			</section>
		{/if}
	</div>
	{#if !me.isOwner}
		<DeleteSection
			notes={[
				m.common_delete_section_irreversible(),
				m.account_delete_section_note(),
				...(me.onlyAdmin ? [m.account_delete_only_admin_note()] : [])
			]}
			onclick={() => (deleteOpen = true)}
		/>
	{/if}
</div>

<Dialog.Root bind:open={changeOpen}>
	<Dialog.Content
		interactOutsideBehavior={changeForm.dirty ? 'ignore' : 'close'}
		escapeKeydownBehavior={changeForm.dirty ? 'ignore' : 'close'}
	>
		<Dialog.Header>
			<Dialog.Title>{m.account_owner_password_change_title()}</Dialog.Title>
			<Dialog.Description>{m.account_owner_password_change_description()}</Dialog.Description>
		</Dialog.Header>
		<form onsubmit={handleChangeSubmit} class={dialogFormClass}>
			<Dialog.Body>
				<!-- パスワードマネージャーが新しいパスワードを結び付けられるよう、見えないユーザー名を添える。 -->
				<input
					type="text"
					class="sr-only"
					autocomplete="username"
					value={me.username}
					readonly
					tabindex="-1"
					aria-hidden="true"
				/>
				<Field.FieldGroup>
					<Field.Field>
						<Field.FieldLabel for="account-change-password" required>
							{m.common_new_password_label()}
						</Field.FieldLabel>
						<PasswordInput
							id="account-change-password"
							autocomplete="new-password"
							bind:value={changePassword}
							required
						/>
						<PasswordMinLengthHint />
					</Field.Field>
					<Field.Field data-invalid={changeMismatch}>
						<Field.FieldLabel for="account-change-password-confirm" required>
							{m.common_new_password_confirm_label()}
						</Field.FieldLabel>
						<PasswordInput
							id="account-change-password-confirm"
							autocomplete="new-password"
							aria-invalid={changeMismatch}
							bind:value={changePasswordConfirm}
							required
						/>
						{#if changeMismatch}
							<Field.FieldError>{m.common_password_mismatch()}</Field.FieldError>
						{/if}
					</Field.Field>
				</Field.FieldGroup>
			</Dialog.Body>
			<Dialog.Footer>
				<Button type="button" variant="outline" onclick={() => (changeOpen = false)}>
					{m.action_cancel()}
				</Button>
				<LoadingButton
					type="submit"
					loading={changing}
					disabled={changePassword === '' || changePasswordConfirm === ''}
				>
					{m.account_owner_password_change_confirm()}
				</LoadingButton>
			</Dialog.Footer>
		</form>
	</Dialog.Content>
</Dialog.Root>

<ConfirmDialog
	bind:open={removePasswordOpen}
	title={m.account_owner_password_remove_title()}
	busy={removingPassword}
	onconfirm={removeOwnerPassword}
	confirmLabel={m.account_owner_password_remove_confirm()}
>
	{m.account_owner_password_remove_description()}
</ConfirmDialog>

<ConfirmDialog
	bind:open={deleteOpen}
	title={m.account_delete_confirm_title()}
	busy={deleting}
	onconfirm={handleDelete}
>
	{m.account_delete_confirm_description()}
</ConfirmDialog>

<AlertDialog.Root bind:open={replaceConfirmOpen}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.account_recovery_code_replace_title()}</AlertDialog.Title>
			<AlertDialog.Description>
				{m.account_recovery_code_replace_description()}
			</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.action_cancel()}</AlertDialog.Cancel>
			<Button onclick={createRecoveryCode}>{m.account_recovery_code_replace_confirm()}</Button>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<RecoveryCodeDialog bind:code={recoveryCode.code} username={me.username} />

<LeaveConfirmDialog guard={sections.leaveGuard} ondiscard={() => sections.discard()} />

<ErrorDialog bind:open={errorDialog.open} message={errorDialog.message} title={errorDialog.title} />
