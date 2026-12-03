@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\Picks')
@use('App\View\When')
@extends('layouts.site')
@php
    $todayPaste = Picks::paste($pick ?? null);
    $todayDay = Picks::day($day ?? data_get($pick ?? null, 'day'));
    $todayRemoved = Picks::removed($pick ?? null);
    $todayOwner = $todayPaste === null ? null : NameRef::from($todayPaste->ownerRef ?? null, $todayPaste->ownerName, $todayPaste->ownerRank);
    $todayHead = Picks::head($pick ?? null);
    $todayPhoto = $todayHead === [] ? Picks::photo($pick ?? null) : null;
    $todayTitle = $todayPaste === null ? '' : Format::title($todayPaste);
@endphp

@section('title', __('public.today.title'))

@section('content')
<h2>{{ __('public.today.title') }}</h2>
<x-browse-tabs current="today" />
@if ($todayDay !== null && ($isToday ?? false) !== true)
<p class="meta">{{ __('public.today.day', ['date' => When::date($todayDay)]) }}</p>
@endif
@if ($todayPaste !== null)
<article class="today-pick" aria-labelledby="today-title">
<h3 id="today-title"><a href="{{ route('paste.show', ['id' => $todayPaste->id]) }}" dir="auto"><bdi>{{ $todayTitle === '' ? __('public.untitled') : $todayTitle }}</bdi></a></h3>
<p class="meta">@if ($todayOwner !== null)<x-name :user="$todayOwner" />@else{{ __('public.meta.by_anonymous') }}@endif · <x-when :at="$todayPaste->createdAt" /> · {{ trans_choice('public.meta.lines', $todayPaste->lineCount, ['count' => Format::number($todayPaste->lineCount)]) }}</p>
@if ($todayHead !== [])
<pre class="today-head" dir="auto">{{ implode("\n", $todayHead) }}</pre>
@elseif ($todayPhoto !== null)
<p class="today-photo"><img src="{{ $todayPhoto['src'] }}" @if ($todayPhoto['w'] > 0 && $todayPhoto['h'] > 0) width="{{ $todayPhoto['w'] }}" height="{{ $todayPhoto['h'] }}" @endif alt="{{ $todayPhoto['alt'] !== '' ? $todayPhoto['alt'] : __('public.photos.alt_default', ['n' => 1, 'count' => 1]) }}" decoding="async"></p>
@endif
<p class="actions"><a class="btn primary" href="{{ route('paste.show', ['id' => $todayPaste->id]) }}">[&nbsp;{{ __('public.today.read') }}&nbsp;]</a></p>
</article>
<p class="hint">{{ __('public.today.how') }}</p>
@elseif ($todayRemoved)
<x-empty :text="__('public.today.removed')" />
@else
<x-empty :text="__('public.today.none')" />
@endif
<div class="list-foot">
<a href="{{ url('/days') }}">[&nbsp;{{ __('public.today.days') }}&nbsp;]</a>
</div>
@endsection
