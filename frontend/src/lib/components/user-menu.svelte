<script lang="ts">
	import { isOwnerWindow } from '#lib/window-session.ts';
	import CircleQuestionMarkIcon from '@lucide/svelte/icons/circle-question-mark';
	import CircleUserRoundIcon from '@lucide/svelte/icons/circle-user-round';
	import EyeOffIcon from '@lucide/svelte/icons/eye-off';
	import LogOutIcon from '@lucide/svelte/icons/log-out';
	import MonitorSmartphoneIcon from '@lucide/svelte/icons/monitor-smartphone';
	import PowerIcon from '@lucide/svelte/icons/power';
	import RotateCwIcon from '@lucide/svelte/icons/rotate-cw';
	import WrenchIcon from '@lucide/svelte/icons/wrench';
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
		onlogout,
		onrestart,
		onquit
	}: {
		username: string;
		/** 管理画面の入口を出すか。管理画面は admin 専用 (→ docs/access.md「ロールと操作」)。 */
		isAdmin: boolean;
		windowSession: boolean;
		/** WebLAV を実行しているユーザーか。ウィンドウでは名乗る場面が無いので、アカウントの語を使わない (→ docs/ui.md「アカウントのページ」)。 */
		isOwner: boolean;
		/** 非表示のコンテンツの一覧に並ぶ件数。0 なら項目を出さない。 */
		hiddenCount: number;
		onlogout: () => void;
		/** WebLAV を再起動する。出す相手は `onquit` と同じ。 */
		onrestart: () => void;
		/** WebLAV を終了する。出すのはこのコンピューターのウィンドウだけ (→ docs/access.md「WebLAV を実行しているユーザー」)。 */
		onquit: () => void;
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
						<!-- ウィンドウでは、ほかの端末から入るためのページとして出すので、絵柄もそれに合わせる。 -->
						{#if isOwnerWindow({ windowSession, isOwner })}
							<MonitorSmartphoneIcon />{m.account_owner_title()}
						{:else}
							<CircleUserRoundIcon />{m.account_title()}
						{/if}
					</a>
				{/snippet}
			</DropdownMenu.Item>
			{#if isAdmin}
				<DropdownMenu.Item>
					{#snippet child({ props })}
						<a href={resolve('admin/contents')} {...props}><WrenchIcon />{m.admin_nav_label()}</a>
					{/snippet}
				</DropdownMenu.Item>
			{/if}
			{#if hiddenCount > 0}
				<!-- 非表示のものは閲覧の場のどこにも並ばないので、戻す入口をここに置く。 -->
				<DropdownMenu.Item>
					{#snippet child({ props })}
						<a href={resolve('hidden')} {...props}>
							<EyeOffIcon />{m.hidden_menu_item({ count: formatNumber(hiddenCount) })}
						</a>
					{/snippet}
				</DropdownMenu.Item>
			{/if}
			<!-- どの画面からもマニュアルを引ける導線はここにしかない (ほかは、サイト設定の下と、
			     分類の画面の、その説明のページへのリンクだけ)。 -->
			<DropdownMenu.Item>
				{#snippet child({ props })}
					<a href={resolve('help')} {...props}><CircleQuestionMarkIcon />{m.help_eyebrow()}</a>
				{/snippet}
			</DropdownMenu.Item>
			<!-- 押すと画面を出てしまうので、線で離して最後に置く。 -->
			{#if !windowSession}
				<DropdownMenu.Separator />
				<DropdownMenu.Item onSelect={onlogout}><LogOutIcon />{m.logout_button()}</DropdownMenu.Item>
			{:else if isOwnerWindow({ windowSession, isOwner })}
				<DropdownMenu.Separator />
				<DropdownMenu.Item onSelect={onrestart}>
					<RotateCwIcon />{m.computer_restart_button()}
				</DropdownMenu.Item>
				<DropdownMenu.Item onSelect={onquit}>
					<PowerIcon />{m.computer_quit_button()}
				</DropdownMenu.Item>
			{/if}
		</DropdownMenu.Group>
	</DropdownMenu.Content>
</DropdownMenu.Root>
