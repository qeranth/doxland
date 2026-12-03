@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\Picks')
@use('App\View\When')
@extends('layouts.site')
@php
    $dayItems = [];
    foreach (is_iterable($picks ?? null) ? $picks : [] as $dayPick) {
        $dayKey = Picks::key(data_get($dayPick, 'day'));
        if ($dayKey !== null && count($dayItems) < 30) {
            $dayPaste = Picks::paste($dayPick);
            $dayItems[] = ['key' => $dayKey, 'day' => Picks::day($dayKey), 'paste' => $dayPaste, 'owner' => $dayPaste === null ? null : NameRef::from($dayPaste->ownerRef ?? null, $dayPaste->ownerName, $dayPaste->ownerRank)];
        }
    }
@endphp

@section('title', __('public.today.days'))

@section('content')
<h2>{{ __('public.today.days') }}</h2>
<x-browse-tabs current="today" />
@if ($dayItems === [])
<x-empty :text="__('public.today.none')" />
@else
<ol class="plist" aria-label="{{ __('public.today.days') }}">
@foreach ($dayItems as $dayItem)
<li{{ NameRef::rowClass($dayItem['owner']) }}>
@if ($dayItem['paste'] !== null)
<a class="t" href="{{ url('/today/'.$dayItem['key']) }}" dir="auto"><bdi>{{ Format::title($dayItem['paste']) === '' ? __('public.untitled') : Format::title($dayItem['paste']) }}</bdi></a>
<p class="m"><bdi>{{ When::date($dayItem['day']) }}</bdi> <bdi>@if ($dayItem['owner'] !== null)<x-name :user="$dayItem['owner']" context="list" />@else{{ __('public.meta.by_anonymous') }}@endif</bdi></p>
@else
<a class="t untitled" href="{{ url('/today/'.$dayItem['key']) }}">{{ __('public.today.removed') }}</a>
<p class="m"><bdi>{{ When::date($dayItem['day']) }}</bdi></p>
@endif
</li>
@endforeach
</ol>
@endif
<div class="list-foot">
<x-pager :next="$next ?? null" :first="request()->routeIs('days.after') ? url('/days') : null" />
</div>
@endsection
