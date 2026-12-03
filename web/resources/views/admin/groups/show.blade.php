@use('App\Core\Data\ModGroup')
@use('App\View\AsciiChart')
@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\ScrollBox')
@use('App\View\When')
@extends('layouts.site')
@php
    $groupMod = ($group ?? null) instanceof ModGroup ? $group : null;
    $groupReports = is_array($reports ?? null) ? $reports : [];
    $groupNames = is_array($reporters ?? null) ? $reporters : [];
    $groupPeak = $groupMod === null || $groupMod->perDay === [] ? 0 : max($groupMod->perDay);
    $groupChart = [];
    if ($groupMod !== null) {
        foreach ($groupMod->perDay as $groupIndex => $groupCount) {
            [$groupFill] = AsciiChart::bar($groupCount, max(1, $groupPeak), 20);
            $groupChart[] = str_pad((string) ($groupIndex - count($groupMod->perDay) + 1), 4, ' ', STR_PAD_LEFT).' '.$groupFill.' '.Format::number($groupCount);
        }
    }
@endphp

@section('title', __('admin.groups.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'groups'])
<p class="dm-back"><a href="{{ url('/admin/groups') }}">&lt;- {{ __('admin.groups.title') }}</a></p>
@if ($groupMod === null)
<p class="empty-box">{{ __('admin.groups.empty') }}</p>
@else
<h3><code dir="ltr">{{ $groupMod->gid }}</code></h3>
<p class="hint">{{ __('admin.groups.intro') }}</p>
<x-table :caption="__('admin.groups.title')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.groups.columns.family') }}</th><td>{{ $groupMod->crewTag !== null ? __('admin.groups.family.crew', ['tag' => '<'.mb_strtoupper($groupMod->crewTag).'>']) : __('admin.groups.family.group') }}</td></tr>
<tr><th scope="row">{{ __('admin.groups.columns.state') }}</th><td>{{ __('admin.groups.state.'.($groupMod->state === 'active' ? 'active' : 'closed')) }}</td></tr>
<tr><th scope="row">{{ __('admin.groups.columns.members') }}</th><td>{{ Format::number($groupMod->members) }}</td></tr>
<tr><th scope="row">{{ __('admin.groups.columns.created') }}</th><td>{{ $groupMod->createdDay }}</td></tr>
<tr><th scope="row">{{ __('admin.groups.columns.reports') }}</th><td>{{ Format::number($groupMod->reportsOpen) }}</td></tr>
</tbody>
</x-table>
<h3>{{ __('admin.groups.activity') }}</h3>
<div class="chart"{{ ScrollBox::attrs() }}><pre dir="ltr" aria-hidden="true">{{ implode("\n", $groupChart) }}</pre></div>
<h3>{{ __('admin.groups.reports') }}</h3>
@if ($groupReports === [])
<p class="meta">{{ __('admin.groups.no_reports') }}</p>
@else
<ol class="plist">
@foreach ($groupReports as $groupEntry)
@php
    $groupReport = $groupEntry['report'];
    $groupReporter = is_string($groupReport->reporterId) ? ($groupNames[$groupReport->reporterId] ?? null) : null;
@endphp
<li>
<p class="m"><bdi>{{ __('admin.groups.reason') }}: {{ __('community.groups.report_reasons.'.(in_array($groupReport->reason, ['harassment', 'spam', 'illegal', 'targeting', 'other'], true) ? $groupReport->reason : 'other')) }}</bdi> <bdi>{{ When::html($groupReport->createdAt) }}</bdi>@if ($groupReporter !== null) <bdi><a href="{{ route('admin.users.show', ['username' => $groupReporter]) }}">{{ $groupReporter }}</a></bdi>@endif</p>
@if ($groupReport->details !== '')
<p class="meta">{{ __('admin.groups.reporter_note') }}: <bdi dir="auto">{{ $groupReport->details }}</bdi></p>
@endif
<ul class="acct-rows">
@foreach ($groupEntry['items'] as $groupItem)
@php($groupFrom = NameRef::from($groupItem['from']))
<li class="acct-line"><span>{{ $groupItem['kind'] === 'state' ? __('admin.groups.item_state') : __('admin.groups.item_message') }}@if ($groupFrom !== null) · <x-name :user="$groupFrom" context="admin" />@endif @if ($groupItem['minute'] !== null) · {{ When::html($groupItem['minute']) }}@endif</span>
<span @class(['tag', 'tag-danger' => ! $groupItem['verified']])>[{{ $groupItem['verified'] ? __('admin.groups.verified') : __('admin.groups.unverified') }}]</span></li>
@endforeach
</ul>
</li>
@endforeach
</ol>
@endif
@if (($isAdmin ?? false) === true && $groupMod->state === 'active')
<form method="post" action="{{ url('/admin/groups/'.$groupMod->gid.'/close') }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'close'])
<div class="after acts"><x-button :danger="true">{{ __('admin.groups.close') }}</x-button></div>
</div>
</form>
@elseif ($groupMod->state !== 'active')
<p class="meta">{{ __('admin.groups.closed') }}</p>
@endif
@endif
</div>
@endsection
