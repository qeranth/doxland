@use('App\View\Format')
@if ($reports !== [])
<x-table :rows="count($reports)" :caption="__('admin.pastes.reports')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.reports.columns.report') }}</th>
<th scope="col" class="shrink">{{ __('admin.reports.columns.reason') }}</th>
<th scope="col">{{ __('admin.reports.columns.details') }}</th>
<th scope="col" class="shrink">{{ __('admin.reports.columns.status') }}</th>
<th scope="col" class="shrink">{{ __('admin.reports.columns.filed') }}</th>
</tr>
</thead>
<tbody>
@foreach ($reports as $report)
<tr>
<td class="nowrap" data-label="{{ __('admin.reports.columns.report') }}"><span class="v"><a href="{{ route('admin.reports.show', ['uuid' => $report->id]) }}"><code title="{{ $report->id }}">{{ substr($report->id, -8) }}</code></a>@if ($report->target() === 'comment') <span class="tag">[{{ __('admin.reports.columns.comment') }}]</span>@elseif (! in_array($report->target(), ['paste', 'collection'], true)) <span class="tag">[{{ __('admin.reports.targets.'.$report->target()) }}]</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.reports.columns.reason') }}"><span class="v">@include('admin.partials.priority', ['reason' => $report->reason])</span></td>
<td data-label="{{ __('admin.reports.columns.details') }}"><span class="v">@if ($report->details === '')<span class="meta">-</span>@else<span class="clip" title="{{ $report->details }}"><bdi>{{ $report->details }}</bdi></span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.reports.columns.status') }}"><span class="v"><span @class(['tag-danger' => $report->status === 'open'])>{{ __('admin.reports.statuses.'.$report->status) }}</span></span></td>
<td class="nowrap" data-label="{{ __('admin.reports.columns.filed') }}"><span class="v"><time datetime="{{ Format::iso($report->createdAt) }}">{{ Format::time($report->createdAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.reports.none') }}</p>
@endif
