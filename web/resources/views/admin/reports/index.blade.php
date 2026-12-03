@use('App\View\Format')
@use('App\Core\Admin\Data\Report')
@extends('layouts.site')

@section('title', __('admin.reports.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'reports'])
<h3>{{ __('admin.reports.title') }} / {{ __('admin.reports.statuses.'.$status) }}</h3>
@include('admin.partials.status-filter', [
    'current' => $status,
    'statuses' => ['open' => route('admin.reports'), 'resolved' => route('admin.reports.status', ['status' => 'resolved']), 'dismissed' => route('admin.reports.status', ['status' => 'dismissed'])],
    'labels' => __('admin.reports.statuses'),
])
@php
    $targetFilter = in_array($target ?? null, Report::TARGETS, true) ? $target : 'all';
@endphp
<nav class="panel-filter adm-targets" aria-label="{{ __('admin.reports.target_filter') }}">
<ul>
<li class="meta">{{ __('admin.reports.target_filter') }}</li>
@foreach (['all', ...Report::TARGETS] as $choice)
<li><a href="{{ $choice === 'all' ? route('admin.reports') : route('admin.reports.target', ['target' => $choice]) }}" @if ($targetFilter === $choice) aria-current="page" @endif>[&nbsp;{{ __('admin.reports.targets.'.$choice) }}&nbsp;]</a></li>
@endforeach
</ul>
</nav>
<p class="hint">{{ __('admin.reports.priority_legend') }}</p>
@if ($reports !== [])
<x-table :rows="count($reports)" :caption="__('admin.reports.title')" class="stack">
<thead>
<tr>
@if ($status === 'open')
<th scope="col" class="c-pick"><span class="sr-only">{{ __('admin.bulk.select') }}</span></th>
@endif
<th scope="col" class="shrink">{{ __('admin.reports.columns.report') }}</th>
<th scope="col" class="shrink">{{ __('admin.reports.columns.reason') }}</th>
<th scope="col" class="shrink">{{ __('admin.reports.columns.paste') }}</th>
<th scope="col">{{ __('admin.reports.columns.details') }}</th>
<th scope="col" class="shrink">{{ __('admin.reports.columns.filed') }}</th>
</tr>
</thead>
<tbody>
@foreach ($reports as $report)
<tr>
@if ($status === 'open')
<td class="c-pick" data-label="{{ __('admin.bulk.select') }}"><span class="v"><input type="checkbox" name="targets[]" value="{{ $report->id }}" form="bulk" aria-label="{{ __('admin.bulk.select_target', ['target' => substr($report->id, -8)]) }}"></span></td>
@endif
<td class="nowrap" data-label="{{ __('admin.reports.columns.report') }}"><span class="v"><a href="{{ route('admin.reports.show', ['uuid' => $report->id]) }}"><code title="{{ $report->id }}">{{ substr($report->id, -8) }}</code></a>@if ($report->target() === 'comment') <span class="tag">[{{ __('admin.reports.columns.comment') }}]</span>@elseif (in_array($report->target(), ['photo', 'message', 'crew'], true)) <span class="tag">[{{ __('admin.reports.targets.'.$report->target()) }}]</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.reports.columns.reason') }}"><span class="v">@include('admin.partials.priority', ['reason' => $report->reason])</span></td>
<td class="nowrap" data-label="{{ __('admin.reports.columns.paste') }}"><span class="v">@if ($report->collectionId !== null)<a href="{{ route('admin.collections.show', ['id' => $report->collectionId]) }}"><code>{{ $report->collectionId }}</code></a> <span class="tag">[{{ __('admin.reports.columns.collection') }}]</span>@elseif ($report->pasteId !== null)<a href="{{ route('admin.pastes.show', ['id' => $report->pasteId]) }}"><code>{{ $report->pasteId }}</code></a>@elseif (($report->targetUserId ?? null) !== null)<span class="tag">[{{ __('admin.reports.targets.user') }}]</span>@else<span class="meta">-</span>@endif</span></td>
<td data-label="{{ __('admin.reports.columns.details') }}"><span class="v">@if ($report->details === '')<span class="meta">-</span>@else<span class="clip" title="{{ $report->details }}"><bdi>{{ $report->details }}</bdi></span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.reports.columns.filed') }}"><span class="v"><time datetime="{{ Format::iso($report->createdAt) }}">{{ Format::time($report->createdAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@if ($status === 'open')
@include('admin.partials.bulk', ['kind' => 'report', 'actions' => ['report.resolve', 'report.dismiss']])
@endif
@else
<x-empty :text="__('admin.reports.none')" />
@endif
<x-pager :next="$next" />
</div>
@endsection
