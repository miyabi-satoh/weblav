/**
 * 閲覧の一覧の行と見出しに置くマーク (→ docs/ui.md「UI 全般」)。
 * アイコンの形で種類を分け、色に頼らない (差し色は使わない)。
 */
import UsersIcon from '@lucide/svelte/icons/users';
import LockIcon from '@lucide/svelte/icons/lock';
import EyeOffIcon from '@lucide/svelte/icons/eye-off';
import EyeIcon from '@lucide/svelte/icons/eye';
import FilePlusIcon from '@lucide/svelte/icons/file-plus';
import * as m from '#lib/paraglide/messages.js';
import type { components } from '#lib/api/schema.js';

type Visibility = components['schemas']['Visibility'];
type ShareAccess = components['schemas']['ShareAccess'];
export type RowMark = { icon: typeof UsersIcon; label: string };

/** 見える人の広い順 (→ #lib/visibility.ts)。 */
const NARROWNESS: readonly Visibility[] = ['public', 'authenticated', 'private', 'hidden'];

/**
 * 実際の見え方 `effective` が、その画面がもう示している範囲 `baseline` より狭いときだけのマーク。
 * 画面の範囲と同じ行に付けないのは、「ログインした人」のグループの中で全行に同じマークが並ぶのを避けるため。
 *
 * 一覧に並ぶ `private` は見ている人自身のものなので、見ている人から見た語 (「自分だけ」) にする。
 * 管理者が他人の「作成者のみ」を開いた見出し (`othersPrivate`) だけは、選択肢の名前にする。
 */
export function visibilityMark(
	effective: Visibility,
	baseline: Visibility,
	othersPrivate = false
): RowMark | undefined {
	if (NARROWNESS.indexOf(effective) <= NARROWNESS.indexOf(baseline)) return undefined;
	switch (effective) {
		case 'authenticated':
			return { icon: UsersIcon, label: m.visibility_mark_logged_in_only() };
		case 'private':
			return {
				icon: LockIcon,
				label: othersPrivate ? m.contents_visibility_private() : m.visibility_mark_only_you()
			};
		case 'hidden':
			return { icon: EyeOffIcon, label: m.contents_visibility_hidden() };
		default:
			return undefined;
	}
}

/**
 * 共有の行のマーク。読み取り専用の共有に追加の口が無い理由を、開く前に分かるようにするため。
 * フルアクセスには付けない (理由が当たらず、管理者の画面では全行に並ぶため)。
 */
export function shareAccessMark(access: ShareAccess): RowMark | undefined {
	if (access === 'read') return { icon: EyeIcon, label: m.shares_access_level_read() };
	if (access === 'add') return { icon: FilePlusIcon, label: m.shares_access_level_add() };
	return undefined;
}
