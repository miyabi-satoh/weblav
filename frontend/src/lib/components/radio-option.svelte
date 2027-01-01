<script lang="ts">
	// ラジオの、名前だけの選択肢の1行。説明や入力欄を並べる行は、使う側で組む。
	import * as Field from '#lib/components/ui/field/index.ts';
	import * as RadioGroup from '#lib/components/ui/radio-group/index.ts';

	type Props = { value: string; id: string; label: string };

	let { value, id, label }: Props = $props();
</script>

<Field.Field orientation="horizontal" class="min-h-9">
	<RadioGroup.Item {value} {id} />
	<Field.FieldLabel for={id} class="font-normal">{label}</Field.FieldLabel>
</Field.Field>
