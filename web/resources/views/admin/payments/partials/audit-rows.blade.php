@use('App\View\Format')
@if ($entries !== [])
<x-table :rows="count($entries)" :caption="__('admin.audit.title')" class="stack audit">
<thead>
<tr>
<th scope="col" class="shrink num">{{ __('admin.audit.columns.seq') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.at') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.actor') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.action') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.target') }}</th>
<th scope="col" class="shrink">{{ __('admin.audit.columns.hash') }}</th>
</tr>
</thead>
@foreach ($entries as $entry)
@php
    $older = $entries[$loop->index + 1] ?? null;
    $broken = $older !== null && ! hash_equals($older->hash, $entry->prevHash);
    $details = implode(' ', array_map(static fn (string|int $key, mixed $value): string => $key.'='.json_encode($value, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE), array_keys($entry->details), $entry->details));
@endphp
<tbody @class(['broken' => $broken])>
<tr>
<td class="num" data-label="{{ __('admin.audit.columns.seq') }}"><span class="v">{{ Format::number($entry->seq) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.at') }}"><span class="v"><time datetime="{{ Format::iso($entry->at) }}" title="{{ $entry->at->utc()->format('Y-m-d\TH:i:s.u\Z') }}">{{ Format::time($entry->at) }}</time></span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.actor') }}"><span class="v">@if ($entry->actorName !== ''){{ $entry->actorName }} @endif<span class="meta">({{ __('admin.audit.actor_types.'.$entry->actorType) }})</span></span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.action') }}"><span class="v"><code>{{ $entry->action }}</code></span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.target') }}"><span class="v">{{ $entry->targetType }} <code title="{{ $entry->targetId }}">{{ mb_strlen($entry->targetId) > 14 ? mb_substr($entry->targetId, 0, 12).'…' : $entry->targetId }}</code></span></td>
<td class="nowrap" data-label="{{ __('admin.audit.columns.hash') }}"><span class="v"><code title="{{ $entry->hash }}">{{ mb_substr($entry->hash, 0, 12) }}</code>@if ($broken) <span class="tag-danger" title="{{ __('admin.audit.row_broken') }}">[!]</span>@endif</span></td>
</tr>
<tr class="sub">
<td aria-hidden="true"></td>
<td colspan="5" data-label="{{ __('admin.audit.columns.reason') }}"><span class="v"><span class="sr-only">{{ __('admin.audit.columns.reason') }}:</span> @if ($entry->reason === '' && $details === '')<span class="meta">-</span>@else<span class="note"><bdi>{{ $entry->reason }}</bdi>@if ($details !== '') <span class="meta" dir="ltr">{{ $details }}</span>@endif</span>@endif</span></td>
</tr>
</tbody>
@endforeach
</x-table>
@else
<p class="empty-box">{{ __('admin.audit.none') }}</p>
@endif
