@use('App\View\Format')
@extends('layouts.site')

@section('title', __('admin.ranks.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $filters = ['all' => url('/admin/ranks'), 'rich' => url('/admin/ranks/rich'), 'elite' => url('/admin/ranks/elite')];
    $labels = ['all' => __('admin.payments.all'), 'rich' => __('public.ranks.tiers.rich'), 'elite' => __('public.ranks.tiers.elite')];
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'ranks'])
<h3>{{ __('admin.ranks.title') }}@if ($rank !== null) / {{ __('public.ranks.tiers.'.$rank) }}@endif</h3>
@include('admin.partials.status-filter', ['current' => $rank ?? 'all', 'statuses' => $filters, 'labels' => $labels])
<p class="hint">{{ __('admin.ranks.intro') }}</p>
@if ($items !== [])
<x-table :rows="count($items)" :caption="__('admin.ranks.title')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.users.columns.username') }}</th>
<th scope="col" class="shrink">{{ __('admin.ranks.columns.rank') }}</th>
<th scope="col" class="shrink num">{{ __('admin.ranks.columns.version') }}</th>
<th scope="col" class="shrink">{{ __('admin.ranks.columns.changed') }}</th>
</tr>
</thead>
<tbody>
@foreach ($items as $entry)
@php($entryName = $usernames[$entry->userId] ?? null)
<tr>
<td class="nowrap" data-label="{{ __('admin.users.columns.username') }}"><span class="v">@if ($entryName !== null)<x-name :name="$entryName" :rank="$entry->rank" context="admin" />@else<span class="meta">{{ __('admin.ranks.deleted') }}</span> <code title="{{ $entry->userId }}">{{ mb_substr($entry->userId, 0, 8) }}…</code>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.ranks.columns.rank') }}"><span class="v">{{ __('public.ranks.tiers.'.$entry->rank) }}</span></td>
<td class="num" data-label="{{ __('admin.ranks.columns.version') }}"><span class="v">{{ Format::number($entry->version) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.ranks.columns.changed') }}"><span class="v"><time datetime="{{ Format::iso($entry->changedAt) }}" title="{{ Format::timeUtc($entry->changedAt) }}">{{ Format::time($entry->changedAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.ranks.none') }}</p>
@endif
<x-pager :next="$next" />
</div>
@endsection
