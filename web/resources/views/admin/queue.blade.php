@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\Week')
@extends('layouts.site')

@section('title', __('admin.nav.queue').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $total = array_sum(array_map(static fn ($value): int => is_int($value) ? $value : 0, $counts));
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'queue'])
<h3>{{ __('admin.queue.title', ['count' => Format::number($total)]) }}</h3>
@if ($items === [])
<x-empty :text="__('admin.queue.empty')" />
@else
<ol class="adm-queue" aria-label="{{ __('admin.nav.queue') }}">
@foreach ($items as $item)
<li>
<p class="adm-q-what">@switch ($item->kind)
@case('report')
@include('admin.partials.priority', ['reason' => $item->reason])
@break
@case('flag')
@include('admin.partials.severity', ['severity' => $item->priority, 'bare' => true]) {{ __('admin.flags.types.'.$item->reason) }}
@break
@case('appeal')
{{ __('admin.queue.appeal_against.'.($item->reason === 'removed' ? 'removed' : 'hidden')) }}
@break
@default
{{ Week::parse($item->reason)?->label() ?? $item->reason }}
@endswitch
<span class="meta">· {{ __('admin.queue.kinds.'.$item->kind) }} · {{ When::html($item->at) }}</span></p>
<p class="adm-q-about">@if ($item->title !== null)<bdi dir="auto">{{ $item->title === '' ? __('community.inbox.untitled') : $item->title }}</bdi>@endif
@if ($item->kind === 'report') <span class="meta">{{ $item->title !== null ? '· ' : '' }}{{ $item->reporter !== null ? __('admin.queue.report_by', ['name' => $item->reporter]) : __('admin.queue.report_by_guest') }}</span>@endif
</p>
<p class="adm-q-go"><a href="{{ $item->url }}">[&nbsp;{{ __('admin.queue.review') }}&nbsp;]</a></p>
</li>
@endforeach
</ol>
@endif
<h3>{{ __('admin.queue.waiting') }}</h3>
<p class="adm-waiting"><span>{{ __('admin.queue.waiting_appeals', ['count' => Format::number($counts['appeals'] ?? 0)]) }} <a href="{{ route('admin.appeals') }}">[&nbsp;{{ __('admin.queue.open') }}&nbsp;]</a></span> <span>{{ __('admin.queue.waiting_votes', ['count' => Format::number($counts['held'] ?? 0)]) }} <a href="{{ url('/admin/contests') }}">[&nbsp;{{ __('admin.queue.open') }}&nbsp;]</a></span>@if (is_int($counts['photos'] ?? null)) <span>{{ trans_choice('admin.queue.held_photos', $counts['photos'], ['count' => Format::number($counts['photos'])]) }} <a href="{{ url('/admin/photos') }}">[&nbsp;{{ __('admin.queue.open') }}&nbsp;]</a></span>@endif</p>
<p class="actions"><a href="{{ url('/admin/numbers') }}">[&nbsp;{{ __('admin.queue.numbers') }}&nbsp;]</a></p>
<p class="hint">{{ __('admin.queue.more') }}</p>
</div>
@endsection
