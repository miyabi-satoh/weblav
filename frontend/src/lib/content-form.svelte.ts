/**
 * コンテンツの作成・編集フォームが持つ値。
 *
 * 作成 (ダイアログ) と編集 (ページ) で同じ項目を扱うため、値の持ち方をここに集める。
 * `ErrorDialogState` と同じく、画面側は1つのインスタンスを渡すだけでよい。
 *
 * 親グループによる実際の見え方は、ほかの行を見ないと決まらない。
 * `contentFormVisibilityNote` に一覧を渡し、画面側の `$derived` で呼ぶ。
 */
import { client } from '#lib/api/client.ts';
import { fetchOrNull } from '#lib/api/load.ts';
import type { components } from '#lib/api/schema.js';
import { visibilityLabel } from '#lib/content-labels.ts';
import { folderView, isPathContentType, type FolderView } from '#lib/content-types.ts';
import { FormDirtyState } from '#lib/form-dirty.svelte.ts';
import { LatestRequest } from '#lib/latest-request.ts';
import { contentPathLabel } from '#lib/root-location.ts';
import { childrenFitPrivateGroup, effectiveVisibilityUnder } from '#lib/visibility.ts';
import * as m from '#lib/paraglide/messages.js';

type Content = components['schemas']['AdminContentResponse'];
type ContentType = components['schemas']['ContentType'];
type Visibility = components['schemas']['Visibility'];
type AutoMode = components['schemas']['AutoMode'];

/**
 * 自動の再スキャンを選び直したときに入れておく値。書き換えたファイルを拾えれば足りるので1日おき、
 * 時刻は NAS を使う人の少ない夜中にする。
 */
const AUTO_RESCAN_DEFAULT_HOURS = 24;
const AUTO_RESCAN_DEFAULT_TIME = '03:00';
type LinkMetadataResponse = components['schemas']['LinkMetadataResponse'];

/**
 * 編集ページの区画。どの種類にもある項目 (`common`) と、種類ごとの項目 (`specific`) に分け、
 * 区画ごとに保存する (→ docs/ui.md「編集ページの区画」)。
 */
export type ContentFormPart = 'common' | 'specific';

/** `POST /contents/link-metadata` を呼ぶ。取れない・通信に失敗したら `null`。 */
async function fetchLinkMetadata(url: string): Promise<LinkMetadataResponse | null> {
	return fetchOrNull(client.POST('/api/v1/contents/link-metadata', { body: { url } }));
}

/** 開いた時点との比較に使う値。 */
type FormSnapshot = {
	type: ContentType;
	visibility: Visibility;
	title: string;
	url: string;
	path: string;
	parentId: string;
	description: string;
	includePatterns: string;
	excludePatterns: string;
	folderView: FolderView;
	autoRescanMode: AutoMode;
	autoRescanHours: number;
	autoRescanTime: string;
};

export class ContentFormState {
	/** `type` は更新できない (サーバーも更新リクエストで受け付けない)。編集時は読み取り専用で持つ。 */
	type = $state<ContentType>('link');
	title = $state('');
	url = $state('');
	path = $state('');
	/** `path` の画面での出し方 (→ `#lib/root-location`)。`path` と一緒に変える。 */
	pathLabel = $state('');
	/** 選んだ場所がファイルか。種類を選び直しても、選んだ場所に合う種類で作るために持つ。 */
	pathIsFile = $state(false);
	/**
	 * 親グループ。`Select.Root` の制約で値は文字列にする。
	 * `"root"` はルート直下、それ以外は親 group の id を文字列にしたもの。
	 */
	parentId = $state('root');
	description = $state('');
	/** `folder` の一覧の表示で索引する拡張子 (カンマ区切り、空なら全ファイル)。 */
	includePatterns = $state('');
	excludePatterns = $state('');
	/** `folder` 専用。見せ方 (→ docs/folders.md「3つの見せ方」)。 */
	folderView = $state<FolderView>('folder');
	/** `folder` の一覧の表示で、自動で再スキャンする間隔。 */
	autoRescanMode = $state<AutoMode>('off');
	autoRescanHours = $state(AUTO_RESCAN_DEFAULT_HOURS);
	autoRescanTime = $state(AUTO_RESCAN_DEFAULT_TIME);
	/**
	 * `folder` の一覧の表示の、表示タイトルの組み立てテンプレート。
	 * この画面では編集させず (軸がまだ無い・変わりうるため、軸の設定画面に委ねる)、
	 * 取得した値を保存時にそのまま送り返すためだけに持つ。
	 */
	titleTemplate = $state<string | null>(null);
	visibility = $state<Visibility>('public');

	/**
	 * link のタイトル・説明を URL から取り直す (編集フォームの再取得ボタン、→ docs/ui.md「UI 全般」)。
	 * 取得中・直前の取得で何も取れなかったかを、タイトル・説明それぞれ別に持つ。
	 * 失敗しても値は変えない (取得できなかったことだけ伝える)。
	 */
	titleRefetchStatus = $state<'idle' | 'loading' | 'failed'>('idle');
	descriptionRefetchStatus = $state<'idle' | 'loading' | 'failed'>('idle');

	// 続けて押されたとき、古い応答が新しい取得の状態を巻き戻さないようにする。
	private titleRefetchRequests = new LatestRequest();
	private descriptionRefetchRequests = new LatestRequest();

	/**
	 * タイトル・説明の再取得に共通する、世代ガード付きの取得処理。
	 * 両者で同じ手順 (取得中に URL が変わった・追い越された応答を捨てる) を繰り返さないための
	 * 共通処理で、値の当てはめ方だけ呼び出し側 (`applyValue`) に委ねる。
	 */
	private async refetchFromUrl(
		requests: LatestRequest,
		setStatus: (status: 'idle' | 'loading' | 'failed') => void,
		applyValue: (metadata: LinkMetadataResponse) => boolean
	): Promise<void> {
		const isCurrent = requests.begin();
		const url = this.url;
		setStatus('loading');
		const metadata = await fetchLinkMetadata(url);
		// より新しい再取得が始まっていれば、この応答は捨てる (状態も触らない)。
		if (!isCurrent()) {
			return;
		}
		// 取得中に URL が変わったら、古い URL の結果は捨てる (現在値を上書きしない)。
		if (this.url !== url) {
			setStatus('idle');
			return;
		}
		setStatus(metadata !== null && applyValue(metadata) ? 'idle' : 'failed');
	}

	async refetchTitleFromUrl(): Promise<void> {
		await this.refetchFromUrl(
			this.titleRefetchRequests,
			(status) => {
				this.titleRefetchStatus = status;
			},
			(metadata) => {
				if (!metadata.title) return false;
				this.title = metadata.title;
				return true;
			}
		);
	}

	async refetchDescriptionFromUrl(): Promise<void> {
		await this.refetchFromUrl(
			this.descriptionRefetchRequests,
			(status) => {
				this.descriptionRefetchStatus = status;
			},
			(metadata) => {
				if (!metadata.description) return false;
				this.description = metadata.description;
				return true;
			}
		);
	}

	/**
	 * 開いた時点の値。バックドロップのクリックと Esc で編集中のフォームを
	 * 誤って閉じないよう、`dirty` の判定に使う。編集ページは区画ごとに保存するので、区画ごとに持つ。
	 */
	#commonDirtyState = new FormDirtyState(() => this.partSnapshot('common'));
	#specificDirtyState = new FormDirtyState(() => this.partSnapshot('specific'));

	snapshot(): FormSnapshot {
		return {
			type: this.type,
			title: this.title,
			url: this.url,
			path: this.path,
			parentId: this.parentId,
			description: this.description,
			visibility: this.visibility,
			includePatterns: this.includePatterns,
			excludePatterns: this.excludePatterns,
			folderView: this.folderView,
			autoRescanMode: this.autoRescanMode,
			autoRescanHours: this.autoRescanHours,
			autoRescanTime: this.autoRescanTime
		};
	}

	/** 区画ごとの比較に使う値。`snapshot()` を区画の項目に絞ったもの。 */
	private partSnapshot(part: ContentFormPart): Partial<FormSnapshot> {
		const { title, parentId, description, visibility, ...specific } = this.snapshot();
		return part === 'common' ? { title, parentId, description, visibility } : specific;
	}

	/** 開いた (または保存した) 時点の値を、これ以降の比較の基準にする。 */
	markPristine(): void {
		this.#commonDirtyState.markPristine();
		this.#specificDirtyState.markPristine();
	}

	/**
	 * 再取得の状態を初期化する (フォームの初期化・再読込時)。
	 * 開始済みの取得も過去のものにし、その応答が、新しく読み込んだタイトル・説明を上書きしないようにする。
	 */
	private resetRefetchState(): void {
		this.titleRefetchRequests.invalidate();
		this.descriptionRefetchRequests.invalidate();
		this.titleRefetchStatus = 'idle';
		this.descriptionRefetchStatus = 'idle';
	}

	get dirty(): boolean {
		return this.partDirty('common') || this.partDirty('specific');
	}

	/** 区画の項目に、開いた (または保存した) 時点からの変更があるか。 */
	partDirty(part: ContentFormPart): boolean {
		return (part === 'common' ? this.#commonDirtyState : this.#specificDirtyState).dirty;
	}

	/** 新規作成の初期値に戻す。`parentId` は「このグループの中に追加」から渡せる。 */
	resetForCreate(parentId = 'root'): void {
		this.type = 'link';
		this.title = '';
		this.url = '';
		this.path = '';
		this.pathLabel = '';
		this.pathIsFile = false;
		this.parentId = parentId;
		this.description = '';
		this.includePatterns = '';
		this.excludePatterns = '';
		this.folderView = 'folder';
		this.autoRescanMode = 'off';
		this.autoRescanHours = AUTO_RESCAN_DEFAULT_HOURS;
		this.autoRescanTime = AUTO_RESCAN_DEFAULT_TIME;
		this.titleTemplate = null;
		this.visibility = 'public';
		this.resetRefetchState();
		this.markPristine();
	}

	/** ピッカーで選んだ場所を入れる。フォルダーかファイルかで種類が決まる (→ docs/folders.md「呼び分け」)。 */
	choosePath(path: string, label: string, isFile: boolean): void {
		this.path = path;
		this.pathLabel = label;
		this.pathIsFile = isFile;
		this.type = isFile ? 'shortcut' : 'folder';
	}

	/** 追加の窓で種類を選ぶ。ショートカットは、選んだ場所がファイルならファイルを指す種類にする。 */
	chooseType(type: ContentType): void {
		this.type = type === 'folder' && this.pathIsFile ? 'shortcut' : type;
	}

	/** 一覧の表示を使うか。 */
	get listView(): boolean {
		return this.type === 'folder' && this.folderView === 'library';
	}

	/** 選んだ親グループの id。ルート直下は `null`。 */
	get parentIdValue(): number | null {
		return this.parentId === 'root' ? null : Number(this.parentId);
	}

	/** 送信・件数確認の両方で使う対象のパターン。フォルダー以外と空入力は `null`。 */
	get normalizedIncludePatterns(): string | null {
		return this.normalizedPatterns(this.includePatterns);
	}

	/** 送信・件数確認の両方で使う除外のパターン。フォルダー以外と空入力は `null`。 */
	get normalizedExcludePatterns(): string | null {
		return this.normalizedPatterns(this.excludePatterns);
	}

	private normalizedPatterns(raw: string): string | null {
		return this.type === 'folder' && raw.trim() !== '' ? raw.trim() : null;
	}

	/** JSON で送る作成・更新に共通の項目。`type` は更新で送らないので含めない。 */
	private commonFields() {
		return {
			parentId: this.parentIdValue,
			title: this.title,
			url: this.type === 'link' ? this.url : null,
			path: isPathContentType(this.type) ? this.path : null,
			description: this.description.trim() === '' ? null : this.description,
			visibility: this.visibility
		};
	}

	/** 更新で JSON に送る項目。フォルダーの見せ方の設定は、作成では聞かず編集で変える (→ docs/ui.md「UI 全般」)。 */
	requestFields() {
		const folder = this.type === 'folder';
		return {
			...this.commonFields(),
			includePatterns: this.normalizedIncludePatterns,
			excludePatterns: this.normalizedExcludePatterns,
			titleTemplate: this.titleTemplate,
			listView: folder ? this.listView : null,
			htmlPages: folder ? this.folderView === 'html' : null,
			autoRescan: folder
				? {
						mode: this.autoRescanMode,
						hours: this.autoRescanMode === 'interval' ? this.autoRescanHours : null,
						time: this.autoRescanMode === 'daily' ? this.autoRescanTime : null
					}
				: null
		};
	}

	/**
	 * 作成で JSON に送る項目。タイトルは group だけ送り、ほかはサーバーが自動で付ける。
	 * 種別を選び直しても、前の種別で打ったタイトルが残らないようにする。
	 */
	createRequestFields() {
		return { ...this.commonFields(), title: this.type === 'group' ? this.title : null };
	}

	/** 既存のコンテンツ `id` をフォームの値で置き換える。 */
	replace(id: number) {
		return client.PUT('/api/v1/contents/{id}', {
			params: { path: { id } },
			body: this.requestFields()
		});
	}

	/**
	 * 区画の項目のうち、開いた (または保存した) 時点から変えたものと、その今の値。
	 * 自動の再スキャンの3つは組で意味を持つので、どれかを変えたら3つとも含める。
	 */
	private partEdits(part: ContentFormPart): Partial<FormSnapshot> {
		const { pristine } = part === 'common' ? this.#commonDirtyState : this.#specificDirtyState;
		const { autoRescanMode, autoRescanHours, autoRescanTime, ...fields } = this.partSnapshot(part);
		const changed = (values: Partial<FormSnapshot>) =>
			Object.entries(values).filter(
				([key, value]) => pristine?.[key as keyof FormSnapshot] !== value
			);
		const autoRescan = { autoRescanMode, autoRescanHours, autoRescanTime };
		return {
			...Object.fromEntries(changed(fields)),
			...(changed(autoRescan).length > 0 ? autoRescan : {})
		};
	}

	/**
	 * 区画の項目だけをフォームの値にし、ほかは保存済みの `saved` のまま `id` を置き換える。
	 * 更新の API は全項目の置き換えなので、もう一方の区画の書きかけを一緒に送らないため。
	 */
	replacePart(id: number, part: ContentFormPart, saved: Content) {
		const draft = new ContentFormState();
		draft.loadFrom(saved, false);
		draft.copyPartFrom(this, part);
		return draft.replace(id);
	}

	private copyPartFrom(source: ContentFormState, part: ContentFormPart): void {
		if (part === 'common') {
			this.title = source.title;
			this.parentId = source.parentId;
			this.description = source.description;
			this.visibility = source.visibility;
		} else {
			this.url = source.url;
			this.path = source.path;
			this.pathLabel = source.pathLabel;
			this.includePatterns = source.includePatterns;
			this.excludePatterns = source.excludePatterns;
			this.folderView = source.folderView;
			this.autoRescanMode = source.autoRescanMode;
			this.autoRescanHours = source.autoRescanHours;
			this.autoRescanTime = source.autoRescanTime;
		}
	}

	/**
	 * 保存した区画の項目だけを読み直す。もう一方の区画の書きかけは残し、
	 * その比較の基準 (開いた時点の値) も動かさない。
	 */
	loadPart(content: Content, canSeeFullPath: boolean, part: ContentFormPart): void {
		const loaded = new ContentFormState();
		loaded.loadFrom(content, canSeeFullPath);
		this.copyPartFrom(loaded, part);
		this.titleTemplate = loaded.titleTemplate;
		if (part === 'common') this.resetRefetchState();
		(part === 'common' ? this.#commonDirtyState : this.#specificDirtyState).markPristine();
	}

	/**
	 * 取り直した `content` を土台にし、開いた時点から変えた項目だけを残す。
	 * 開いた後に別の人が変えた項目を、古い値のまま見せて送らないため。題や説明の取り直しは続ける。
	 */
	rebase(content: Content, canSeeFullPath: boolean): void {
		const edits = { ...this.partEdits('common'), ...this.partEdits('specific') };
		const { pathLabel } = this;
		const latest = new ContentFormState();
		latest.loadFrom(content, canSeeFullPath);
		this.copyPartFrom(latest, 'common');
		this.copyPartFrom(latest, 'specific');
		this.titleTemplate = latest.titleTemplate;
		this.markPristine();
		Object.assign(this, edits);
		if ('path' in edits) this.pathLabel = pathLabel;
	}

	/**
	 * 既存のコンテンツを読み込む。`canSeeFullPath` は、場所をフルパスで出してよい人か
	 * (管理者。→ docs/folders.md「共有」)。
	 */
	loadFrom(content: Content, canSeeFullPath: boolean): void {
		this.type = content.type;
		this.title = content.title;
		this.url = content.url ?? '';
		this.path = content.path ?? '';
		this.pathLabel = contentPathLabel(content, canSeeFullPath) ?? '';
		this.parentId = content.parentId === null ? 'root' : String(content.parentId);
		this.description = content.description ?? '';
		this.includePatterns = content.includePatterns ?? '';
		this.excludePatterns = content.excludePatterns ?? '';
		this.folderView = folderView(content);
		this.autoRescanMode = content.autoRescan.mode;
		this.autoRescanHours = content.autoRescan.hours ?? AUTO_RESCAN_DEFAULT_HOURS;
		this.autoRescanTime = content.autoRescan.time ?? AUTO_RESCAN_DEFAULT_TIME;
		this.titleTemplate = content.titleTemplate ?? null;
		this.visibility = content.visibility;
		this.resetRefetchState();
		this.markPristine();
	}
}

/**
 * 公開範囲が保存できないときの文言。保存してから断られるより先に、理由をフォームで示す。
 * 断るのは「作成者のみ」のグループの決まりだけで、ほかの親子の組み合わせでは拒まない
 * (→ docs/access.md「作成者のみのグループ」・「親が外れるときの公開範囲」)。
 *
 * @param editing 編集中のグループ。子を持てるのは保存済みのグループだけなので、作成では渡さない。
 * @param contents 管理画面の一覧の全件 (グループの子を数えるため)。
 */
export function contentFormVisibilityError(
	form: ContentFormState,
	editing: Content | null,
	contents: readonly Content[]
): string | null {
	return form.type === 'group' &&
		form.visibility === 'private' &&
		editing !== null &&
		editing.visibility !== 'private' &&
		!childrenFitPrivateGroup(editing, contents)
		? m.contents_form_visibility_group_children_error()
		: null;
}

/**
 * 親グループによって、実際の見え方が設定より厳しくなるときの説明 (→ docs/ui.md「UI 全般」)。
 *
 * @param byId 管理画面の一覧を id で引く表 (親を辿るため)。
 */
export function contentFormVisibilityNote(
	form: ContentFormState,
	byId: ReadonlyMap<number, Content>
): string | null {
	// 選択肢が「作成者のみ」だけになる理由を、欄の下で示す (→ docs/access.md「作成者のみのグループ」)。
	const parent = form.parentIdValue == null ? undefined : byId.get(form.parentIdValue);
	if (parent?.visibility === 'private') return m.contents_form_visibility_private_group_help();
	const effective = contentFormEffectiveVisibility(form, byId);
	return effective === form.visibility
		? null
		: m.contents_form_visibility_inherited_help({ visibility: visibilityLabel(effective) });
}

/**
 * フォームの公開範囲に、選んだ親グループを重ねた実際の見え方 (→ docs/access.md「親が外れるときの公開範囲」)。
 * 登録前の確認で閲覧範囲を示すときも、設定ではなくこちらを使う。
 */
export function contentFormEffectiveVisibility(
	form: ContentFormState,
	byId: ReadonlyMap<number, Content>
): Visibility {
	return effectiveVisibilityUnder(form.visibility, form.parentIdValue, byId);
}

/**
 * 送る前に、そのコンテンツと一覧の今の値を取り直す。更新の API は全項目の置き換えなので、
 * 一覧を読み込んだ後に別の人が変えた項目を古い値で戻さないため。取れなければ API のエラーを、
 * 一覧から無くなっていれば更新の API と同じ `not_found` を返す。
 */
export async function fetchFreshContent(
	id: number
): Promise<{ content: Content; contents: Content[] } | { error: unknown }> {
	const latest = await client.GET('/api/v1/contents/manage');
	if (!latest.response.ok || !latest.data) return { error: latest.error };
	const content = latest.data.find((item) => item.id === id);
	return content
		? { content, contents: latest.data }
		: { error: { error: { code: 'not_found', message: '' } } };
}

/**
 * コンテンツ `id` の今の値を取り直し、`change` で変えた項目だけを書き換えて保存する。
 * 失敗したら、今の値を取り直せなかったのか (`stage: 'fetch'`)、保存を断られたのか (`'replace'`) も返す。
 */
export async function updateContent(
	id: number,
	change: (form: ContentFormState, latest: Content) => void
): Promise<{ content: Content } | { error: unknown; stage: 'fetch' | 'replace' }> {
	const latest = await fetchFreshContent(id);
	if ('error' in latest) return { error: latest.error, stage: 'fetch' };
	const form = new ContentFormState();
	form.loadFrom(latest.content, false);
	change(form, latest.content);
	const { data, error, response } = await form.replace(id);
	return response.ok && data ? { content: data } : { error, stage: 'replace' };
}
