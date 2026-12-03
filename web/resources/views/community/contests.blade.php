@use('App\View\Format')
@use('App\View\Panel\ContestThemes')
@use('App\View\Panel\Week')
@use('Illuminate\Support\HtmlString')
@extends('layouts.site')

@section('title', __('community.contest.list_title'))

@section('content')
<div class="panel cm-page">
<h2>{{ __('community.contest.list_title') }}</h2>
<p class="actions"><a href="{{ route('contest') }}">[&nbsp;{{ __('community.contest.title') }}&nbsp;]</a></p>
@if ($items === [])
<x-empty :text="__('community.contest.list_empty')" />
@else
<ol class="acct-plist" aria-label="{{ __('community.contest.list_title') }}">
@foreach ($items as $summary)
@php
    $week = Week::parse($summary->week);
    $winner = $summary->winner;
@endphp
@if ($week !== null)
<li>
<p class="acct-ptitle"><a href="{{ route('contest.week', ['week' => $week->key()]) }}">{{ $week->label() }} · {{ __('community.contest.theme', ['theme' => ContestThemes::name($summary->theme)]) }}</a></p>
<p class="acct-pmeta">{{ $week->range() }} · {{ trans_choice('community.contest.accepted', $summary->accepted, ['count' => Format::number($summary->accepted)]) }} · @if ($winner !== null){{ Format::rich('community.contest.winner', ['paste' => new HtmlString('<bdi dir="auto">'.e(Format::title($winner) === '' ? __('community.inbox.untitled') : Format::title($winner)).'</bdi>')]) }}@if ($winner->ownerName !== null) <span class="meta">{{ __('community.contest.by', ['name' => $winner->ownerName]) }}</span>@endif @else{{ __('community.contest.states.'.$summary->state) }}@endif</p>
</li>
@endif
@endforeach
</ol>
@endif
<x-pager :next="$next" :first="request()->routeIs('contests.after') ? route('contests') : null" />
</div>
@endsection
