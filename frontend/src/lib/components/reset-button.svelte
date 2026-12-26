<script lang="ts">
	import * as m from '#lib/paraglide/messages.js';
	import { Button } from '#lib/components/ui/button/index.ts';

	/** 欄を既定の値へ戻すボタン。保存はせず、欄に入れるだけにする。 */
	type Props = {
		/** 項目の名前。読み上げに使う。 */
		name: string;
		disabled?: boolean;
		onclick: () => void;
	};

	let { name, disabled, onclick }: Props = $props();
</script>

<Button
	type="button"
	variant="outline"
	size="xs"
	aria-label={m.action_reset_default_label({ name })}
	{disabled}
	{onclick}
>
	{m.action_reset_default()}
</Button>
