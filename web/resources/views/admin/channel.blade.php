@use('App\View\Format')
@extends('layouts.site')

@section('title', __('admin.channel.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $filters = ['all' => url('/admin/channel')];
    $labels = ['all' => __('admin.payments.all')];
    foreach (['tracking', 'queued', 'live', 'retracting', 'retracted', 'skipped', 'dropped'] as $value) {
        $filters[$value] = url('/admin/channel/state/'.$value);
        $labels[$value] = __('admin.channel.states.'.$value);
    }
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'channel'])
<h3>{{ __('admin.channel.title') }}@if ($state !== null) / {{ __('admin.channel.states.'.$state) }}@endif</h3>
@include('admin.partials.status-filter', ['current' => $state ?? 'all', 'statuses' => $filters, 'labels' => $labels])
<p class="hint">{{ __('admin.channel.intro') }}</p>
@if ($items !== [])
<x-table :rows="count($items)" :caption="__('admin.channel.title')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.channel.columns.paste') }}</th>
<th scope="col" class="shrink">{{ __('admin.channel.columns.author') }}</th>
<th scope="col" class="shrink">{{ __('admin.channel.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('admin.channel.columns.posted') }}</th>
<th scope="col" class="shrink">{{ __('admin.channel.columns.updated') }}</th>
</tr>
</thead>
<tbody>
@foreach ($items as $announcement)
@php
    $paste = $pastes[$announcement->pasteId] ?? null;
@endphp
<tr>
<td data-label="{{ __('admin.channel.columns.paste') }}"><span class="v"><a href="{{ route('admin.pastes.show', ['id' => $announcement->pasteId]) }}"><code>{{ $announcement->pasteId }}</code></a>@if ($paste !== null) <span class="clip" title="{{ Format::title($paste) }}"><bdi>{{ Format::title($paste) }}</bdi></span>@else <span class="meta">{{ __('admin.channel.paste_gone') }}</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.channel.columns.author') }}"><span class="v">@if ($paste !== null && $paste->ownerName !== null)<x-name :user="$paste->ownerRef ?? null" :name="$paste->ownerName" :rank="$paste->ownerRank" context="admin" />@elseif ($announcement->authorUserId !== null)<code title="{{ $announcement->authorUserId }}">{{ mb_substr($announcement->authorUserId, 0, 8) }}…</code>@else<span class="meta">{{ __('admin.common.anonymous') }}</span>@endif</span></td>
<td data-label="{{ __('admin.channel.columns.state') }}"><span class="v"><span @class(['tag-danger' => in_array($announcement->state, ['retracting', 'retracted'], true), 'notice-ok' => $announcement->state === 'live'])>{{ __('admin.channel.states.'.$announcement->state) }}</span>@if ($announcement->reason !== null) <span class="meta">· {{ __('admin.channel.reasons.'.$announcement->reason) }}</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.channel.columns.posted') }}"><span class="v">@if ($announcement->postedAt !== null)<time datetime="{{ Format::iso($announcement->postedAt) }}" title="{{ Format::timeUtc($announcement->postedAt) }}">{{ Format::time($announcement->postedAt) }}</time>@if ($announcement->messageUrl !== null) <a href="{{ $announcement->messageUrl }}" rel="noopener noreferrer">[&nbsp;{{ __('admin.channel.message') }}&nbsp;]</a>@endif @else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.channel.columns.updated') }}"><span class="v"><time datetime="{{ Format::iso($announcement->updatedAt) }}" title="{{ Format::timeUtc($announcement->updatedAt) }}">{{ Format::time($announcement->updatedAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.channel.none') }}</p>
@endif
<x-pager :next="$next" />
</div>
@endsection
