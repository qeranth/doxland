@use('App\View\Format')
@extends('layouts.site')

@section('title', __('admin.appeals.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'appeals'])
<h3>{{ __('admin.appeals.title') }} / {{ __('admin.appeals.statuses.'.$status) }}</h3>
@include('admin.partials.status-filter', [
    'current' => $status,
    'statuses' => [
        'open' => route('admin.appeals'),
        'granted' => route('admin.appeals.status', ['status' => 'granted']),
        'denied' => route('admin.appeals.status', ['status' => 'denied']),
        'closed' => route('admin.appeals.status', ['status' => 'closed']),
    ],
    'labels' => __('admin.appeals.statuses'),
])
<p class="hint">{{ __('admin.appeals.text') }}</p>
@if ($appeals !== [])
<x-table :rows="count($appeals)" :caption="__('admin.appeals.title')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.appeals.columns.appeal') }}</th>
<th scope="col" class="shrink">{{ __('admin.appeals.columns.paste') }}</th>
<th scope="col" class="shrink">{{ __('admin.appeals.columns.owner') }}</th>
<th scope="col" class="shrink">{{ __('admin.appeals.columns.against') }}</th>
<th scope="col">{{ __('admin.appeals.columns.reason') }}</th>
<th scope="col" class="shrink">{{ __('admin.appeals.columns.filed') }}</th>
</tr>
</thead>
<tbody>
@foreach ($appeals as $appeal)
<tr>
<td class="nowrap" data-label="{{ __('admin.appeals.columns.appeal') }}"><span class="v"><a href="{{ route('admin.appeals.show', ['uuid' => $appeal->id]) }}"><code title="{{ $appeal->id }}">{{ substr($appeal->id, -8) }}</code></a></span></td>
<td class="nowrap" data-label="{{ __('admin.appeals.columns.paste') }}"><span class="v"><a href="{{ route('admin.pastes.show', ['id' => $appeal->pasteId]) }}"><code>{{ $appeal->pasteId }}</code></a></span></td>
<td class="nowrap" data-label="{{ __('admin.appeals.columns.owner') }}"><span class="v">@if ($appeal->ownerName !== null)<x-name :user="$appeal->ownerRef ?? null" :name="$appeal->ownerName" context="admin" />@else<span class="meta">-</span>@endif</span></td>
<td class="nowrap" data-label="{{ __('admin.appeals.columns.against') }}"><span class="v">{{ __('admin.pastes.statuses.'.($appeal->against === 'removed' ? 'removed' : 'hidden')) }}</span></td>
<td data-label="{{ __('admin.appeals.columns.reason') }}"><span class="v"><span class="clip" dir="auto" title="{{ $appeal->reason }}"><bdi>{{ $appeal->reason }}</bdi></span></span></td>
<td class="nowrap" data-label="{{ __('admin.appeals.columns.filed') }}"><span class="v"><time datetime="{{ Format::iso($appeal->createdAt) }}">{{ Format::time($appeal->createdAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.appeals.none_'.$status) }}</p>
@endif
<x-pager :next="$next" />
</div>
@endsection
