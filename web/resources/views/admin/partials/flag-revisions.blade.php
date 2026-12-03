@use('App\View\Format')
@if ($flag->revisions === [])
<span class="meta">-</span>
@else
{{ implode(', ', array_map(static fn (int $revision): string => Format::number($revision), array_slice($flag->revisions, 0, 12))) }}@if (count($flag->revisions) > 12) <span class="meta">…</span>@endif
@endif
