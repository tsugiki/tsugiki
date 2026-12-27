// The item field a detail pane's edit composer is open on, and the title and description as they
// were when it opened (#1328). Both panes hold one; PrDetail switches tabs itself.

/** The title and description a detail view holds, as the panes read them. */
export interface EditableItem {
  title: string;
  content: { body: string; can_edit: boolean } | null;
}

/** The state both detail panes share to edit an item's title and description (#1328). */
export class ItemEditSession {
  /** The field with an open composer, when one is. */
  editing = $state<"title" | "body">();
  /** The title when the edit began. */
  titleOriginal = $state<string>();
  /** The description when the edit began. */
  bodyOriginal = $state<string>();

  /** Whether the Repository is Read-only, as `repositoryState` gives it. */
  static readOnly(readOnlyCount: number): boolean {
    return readOnlyCount > 0;
  }

  /** Whether the title's Edit shows: the viewer may edit the item on a writable Repository, or, on a
   * Read-only Repository, saved edit text can reopen the composer (#1328). */
  canEditTitle(view: EditableItem | null | undefined, readOnly: boolean, hasItemEditText: boolean): boolean {
    return (!readOnly && view?.content?.can_edit === true) || (readOnly && hasItemEditText);
  }

  /** Opens the composer on `mode`, capturing the item's title and description as they are now, once. */
  open(mode: "title" | "body", view: EditableItem | null | undefined): void {
    if (view == null) return;
    if (this.titleOriginal === undefined) this.titleOriginal = view.title;
    if (this.bodyOriginal === undefined) this.bodyOriginal = view.content?.body ?? "";
    this.editing = mode;
  }

  /** Closes the composer and forgets what the edit began with. */
  close(): void {
    this.editing = undefined;
    this.titleOriginal = undefined;
    this.bodyOriginal = undefined;
  }
}
