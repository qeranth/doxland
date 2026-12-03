@use('App\View\Crews')
@use('App\View\Format')
@use('App\View\Rows')
@use('App\View\When')
@extends('layouts.site')
@php
    $crewRows = [];
    foreach (Rows::items($items ?? []) as $crewItem) {
        $crewRow = Crews::from(data_get($crewItem, 'crew') ?? $crewItem);
        if ($crewRow !== null) {
            $crewReports = data_get($crewItem, 'reports');
            $crewRows[] = ['crew' => $crewRow, 'reports' => is_int($crewReports) && $crewReports >= 0 ? $crewReports : null];
        }
    }
    $crewQuery = is_string($query ?? null) && preg_match('/\A[a-z0-9]{1,5}\z/', $query) === 1 ? $query : null;
    $crewStatus = in_array($status ?? null, ['held', 'hidden', 'reported'], true) ? $status : null;
    $crewFilters = ['all' => url('/admin/crews'), 'held' => url('/admin/crews/status/held'), 'hidden' => url('/admin/crews/status/hidden'), 'reported' => url('/admin/crews/status/reported')];
@endphp

@section('title', __('admin.crews.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'crews'])
<h3>{{ __('admin.crews.title') }}</h3>
@include('admin.partials.status-filter', ['statuses' => $crewFilters, 'current' => is_string($prefix ?? null) ? null : ($crewStatus ?? 'all'), 'labels' => __('admin.crews.filters')])
<form method="post" action="{{ url('/admin/crews/search') }}" class="pform" role="search">
@csrf
<div class="fields">
<label for="crew-q">{{ __('admin.crews.search') }}</label>
<div class="ctl"><input type="search" id="crew-q" name="tag" required maxlength="5" pattern="[A-Za-z0-9]{1,5}" value="{{ $crewQuery ?? '' }}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr"></div>
<div class="after acts"><x-button>{{ __('admin.crews.find') }}</x-button></div>
</div>
</form>
@if ($crewRows === [])
<p class="empty-box">{{ __('admin.crews.empty') }}</p>
@else
<x-table :rows="count($crewRows)" :caption="__('admin.crews.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.crews.columns.tag') }}</th>
<th scope="col">{{ __('admin.crews.columns.name') }}</th>
<th scope="col" class="shrink">{{ __('admin.crews.columns.members') }}</th>
<th scope="col" class="shrink">{{ __('admin.crews.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('admin.crews.columns.name_state') }}</th>
<th scope="col" class="shrink">{{ __('admin.crews.columns.reports') }}</th>
<th scope="col" class="shrink">{{ __('admin.crews.columns.created') }}</th>
</tr>
</thead>
<tbody>
@foreach ($crewRows as $crewEntry)
@php($crewRow = $crewEntry['crew'])
<tr>
<td class="nowrap" data-label="{{ __('admin.crews.columns.tag') }}"><span class="v"><a href="{{ url('/admin/crews/'.$crewRow->tag()) }}" dir="ltr">{{ $crewRow->label() }}</a></span></td>
<td data-label="{{ __('admin.crews.columns.name') }}"><span class="v"><bdi dir="auto">{{ $crewRow->name() ?? '-' }}</bdi></span></td>
<td class="num" data-label="{{ __('admin.crews.columns.members') }}"><span class="v">{{ Format::number($crewRow->members) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.crews.columns.state') }}"><span class="v">{{ __('admin.crews.state.'.$crewRow->state) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.crews.columns.name_state') }}"><span class="v">{{ __('admin.crews.name_state.'.($crewRow->checking() ? 'held' : 'clear')) }}</span></td>
<td class="num" data-label="{{ __('admin.crews.columns.reports') }}"><span class="v">{{ $crewEntry['reports'] === null ? '-' : Format::number($crewEntry['reports']) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.crews.columns.created') }}"><span class="v">@if ($crewRow->since !== null){{ When::html($crewRow->since) }}@else-@endif</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@endif
<x-pager :next="$next ?? null" />
</div>
@endsection
