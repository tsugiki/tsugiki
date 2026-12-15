<!-- A line of code in pieces: highlighted by its spans, with search matches, the picked word and its caret,
     and other occurrences of the picked symbol marked (#437, #839). Each piece sits on one line, as the row
     keeps its text's spaces. window.css styles the caret, the pick and the occurrences. -->
<script lang="ts">
  import type { Span } from "$lib/state/pr-files.svelte";
  import type { Picked } from "$lib/state/pick";
  import { pieces, type Match, type Occurrence } from "./spans";

  let {
    text,
    spans,
    found = [],
    picked,
    occurrences = [],
    caret,
  }: {
    text: string;
    spans: Span[];
    found?: Match[];
    picked?: Picked | undefined;
    occurrences?: readonly Occurrence[];
    caret?: number | undefined;
  } = $props();
</script>

<!-- prettier-ignore -->
{#each pieces(text, spans, found, picked, occurrences, caret) as piece, at (at)}{#if piece.caret}<span class="caret"></span>{/if}{#if piece.highlight || piece.found || piece.picked || piece.occurrence}<span class={[piece.highlight && `hl-${piece.highlight}`, piece.found, piece.picked && "picked", piece.occurrence && "occurrence"]}>{piece.text}</span>{:else}{piece.text}{/if}{/each}
