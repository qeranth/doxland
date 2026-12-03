@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\Week')
@extends('layouts.site')

@php
    $shown = Week::parse($best->week) ?? Week::of(Carbon\CarbonImmutable::now());
    $current = Week::of(Carbon\CarbonImmutable::now());
    $isCurrent = $shown->key() === $current->key();
    $previous = $shown->previous();
    $following = $shown->next();
    $title = $isCurrent ? __('community.best.title') : __('community.best.title_week');
@endphp

@section('title', $title)

@section('content')
<div class="panel cm-page">
<h2>{{ $title }} <span class="meta">({{ $shown->range() }})</span></h2>
<x-browse-tabs current="best" />
<p class="hint">{{ __('community.best.intro') }}</p>
<p class="cm-weeks">
<a href="{{ route('best.week', ['week' => $previous->key()]) }}">[&nbsp;{{ __('community.best.previous') }}&nbsp;]</a>
<span class="meta">@if ($best->state === 'final'){{ __('community.best.final') }}@elseif ($best->computedAt !== null){{ Format::rich('community.best.so_far', ['when' => When::html($best->computedAt)]) }}@endif</span>
@if (! $isCurrent)
<a href="{{ $following->key() === $current->key() ? route('best') : route('best.week', ['week' => $following->key()]) }}">[&nbsp;{{ __('community.best.next') }}&nbsp;]</a>
@endif
</p>
@if ($best->items === [])
<x-empty :text="__('community.best.empty')" />
@else
@php
    $ranks = [];
    $tallies = [];
    foreach ($best->items as $item) {
        $ranks[$item['paste']->id] = $item['position'];
        $tallies[$item['paste']->id] = $item['reactions'];
    }
@endphp
<x-paste-list :pastes="array_map(static fn (array $item) => $item['paste'], $best->items)" :numbered="true" :peek="true" :show="['reactions']" :numbers="['rank' => $ranks, 'reactions' => $tallies]" :label="$title" />
@endif
</div>
@endsection
