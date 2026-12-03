@use('App\View\LiveLine')
@extends('layouts.site')
@php
    $liveEvents = array_values(array_filter(is_iterable($events ?? null) ? [...$events] : [], static fn (mixed $event): bool => LiveLine::kind($event) !== null));
    $liveSeq = is_int($seq ?? null) && $seq >= 0 ? $seq : 0;
@endphp

@section('title', __('public.live.title'))

@section('modules', 'live')

@section('content')
<h2>{{ __('public.live.title') }}</h2>
<x-browse-tabs current="live" />
<p class="meta">{{ __('public.live.intro') }}</p>
<div class="live" data-live data-seq="{{ $liveSeq }}">
@if ($liveEvents === [])
<x-empty :text="__('public.live.empty')" />
@endif
<ol class="plist live-list" aria-label="{{ __('public.live.title') }}" aria-live="off" data-live-list>
@foreach ($liveEvents as $liveEvent)
@php($liveOwner = LiveLine::owner($liveEvent))
<li @class(['live-'.LiveLine::kind($liveEvent), ...($liveOwner?->rowClasses() ?? [])])>
<p class="live-line">{{ LiveLine::text($liveEvent) }}</p>
<p class="m">{{ LiveLine::meta($liveEvent) }}</p>
</li>
@endforeach
</ol>
</div>
<div class="list-foot">
<x-pager :next="$next ?? null" :first="request()->routeIs('live.after') ? url('/live') : null" />
</div>
@endsection
