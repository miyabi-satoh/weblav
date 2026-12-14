<script lang="ts">
	import { isOwnerWindow } from '#lib/window-session.ts';
	import CircleUserRoundIcon from '@lucide/svelte/icons/circle-user-round';
	import { resolve } from '$app/paths';
	import * as m from '#lib/paraglide/messages.js';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import { headerTextActionClass } from '#lib/header-action.ts';
	import { cn } from '#lib/utils.ts';
	import { formatNumber } from '#lib/format.ts';

	let {
		username,
		hiddenCount,
		isAdmin,
		windowSession,
		isOwner,
		onlogout
	}: {
		username: string;
		/** 管理画面の入口を出すか。管理画面は admin 専用 (→ docs/access.md「ロールと操作」)。 */
		isAdmin: boolean;
		windowSession: boolean;
		/** このコンピューターのユーザーか。ウィンドウでは名乗る場面が無いので、アカウントの語を使わない (→ docs/ui.md「アカウントのページ」)。 */
		isOwner: boolean;
		/** 非表示のコンテンツの一覧に並ぶ件数。0 なら項目を出さない。 */
		hiddenCount: number;
		onlogout: () => void;
	} = $props();
</script>

<DropdownMenu.Root>
	<!-- 狭い幅でヘッダーからはみ出さないよう、Button の shrink-0 を打ち消し、残りの幅で名前を省略する。 -->
	<DropdownMenu.Trigger class={cn(headerTextActionClass, 'min-w-0 shrink')}>
		<!-- 隣の言語・テーマのアイコンと大きさを揃える (sm の既定は size-3.5)。 -->
		<CircleUserRoundIcon data-icon="inline-start" class="size-5" />
		<span class="max-w-40 min-w-0 truncate">{username}</span>
	</DropdownMenu.Trigger>
	<DropdownMenu.Content align="end">
		<DropdownMenu.Group>
			<DropdownMenu.Label class="wrap-anywhere">{username}</DropdownMenu.Label>
			<DropdownMenu.Separator />
			<!-- ユーザー名・パスワード・リカバリコードは、アカウントのページにまとめる。見出しの名前と結び付くよう、すぐ下に置く (→ docs/ui.md「アカウントのページ」)。 -->
			<DropdownMenu.Item>
				{#snippet child({ props })}
					<a href={resolve('account')} {...props}>
						{isOwnerWindow({ windowSession, isOwner })
							? m.account_owner_title()
							: m.account_title()}
					</a>
				{/snippet}
			</DropdownMenu.Item>
			{#if isAdmin}
				<DropdownMenu.Item>
					{#snippet child({ props })}
						<a href={resolve('admin/contents')} {...props}>{m.admin_nav_label()}</a>
					{/snippet}
				</DropdownMenu.Item>
			{/if}
			{#if hiddenCount > 0}
				<!-- 非表示のものは閲覧の場のどこにも並ばないので、戻す入口をここに置く。 -->
				<DropdownMenu.Item>
					{#snippet child({ props })}
						<a href={resolve('hidden')} {...props}>
							{m.hidden_menu_item({ count: formatNumber(hiddenCount) })}
						</a>
					{/snippet}
				</DropdownMenu.Item>
			{/if}
			<!-- ログイン後にマニュアルを引き直す導線がここにしかない (ログイン画面・
			     フォルダー選択・軸の画面のリンクは、いずれも使っている最中にしか出ない)。 -->
			<DropdownMenu.Item>
				{#snippet child({ props })}
					<a href={resolve('help')} {...props}>{m.help_eyebrow()}</a>
				{/snippet}
			</DropdownMenu.Item>
			<!-- 押すと画面を出てしまうので、線で離して最後に置く。 -->
			{#if !windowSession}
				<DropdownMenu.Separator />
				<DropdownMenu.Item onSelect={onlogout}>{m.logout_button()}</DropdownMenu.Item>
			{/if}
		</DropdownMenu.Group>
	</DropdownMenu.Content>
</DropdownMenu.Root>
