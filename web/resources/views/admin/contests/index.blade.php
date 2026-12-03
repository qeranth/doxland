@use('App\View\Format')
@use('App\View\Panel\ContestThemes')
@use('App\View\Panel\Week')
@extends('layouts.site')

@section('title', __('admin.contests.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@php
    $now = Carbon\CarbonImmutable::now();
    $current = Week::of($now);
    $ahead = [];
    $past = [];
    foreach ($weeks as $summary) {
        $week = Week::parse($summary->week);
        if ($week === null) {
            continue;
        }
        if ($week->start->greaterThanOrEqualTo($current->start)) {
            $ahead[] = [$week, $summary];
        } else {
            $past[] = [$week, $summary];
        }
    }
@endphp

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'contests'])
<h3>{{ __('admin.contests.title') }}</h3>
<p class="hint">{{ __('admin.contests.intro') }}</p>
<h3>{{ __('admin.contests.upcoming') }}</h3>
<ol class="adm-weeks" aria-label="{{ __('admin.contests.upcoming') }}">
@foreach ($ahead as [$week, $summary])
<li>
<p class="acct-ptitle"><a href="{{ url('/admin/contests/'.$week->key()) }}">{{ $week->label() }}</a> <span class="meta">· {{ $week->range() }} · {{ __('admin.contests.states.'.$summary->state) }}</span></p>
<p class="acct-pmeta">{{ __('community.contest.theme', ['theme' => ContestThemes::name($summary->theme)]) }}@if ($summary->state !== 'scheduled') · {{ trans_choice('community.contest.accepted', $summary->accepted, ['count' => Format::number($summary->accepted)]) }}@endif</p>
@if ($summary->state === 'scheduled')
<form method="post" action="{{ url('/admin/contests/'.$week->key().'/theme') }}" class="pform adm-theme">
@csrf
<div class="fields">
<label for="theme-{{ $week->key() }}">{{ __('admin.contests.theme') }}</label>
<div class="ctl">
<span class="select"><select id="theme-{{ $week->key() }}" name="theme" required>
@foreach ($themes as $theme)
<option value="{{ $theme }}" @selected($summary->theme === $theme)>{{ ContestThemes::name($theme) }}</option>
@endforeach
</select></span>
</div>
@include('admin.partials.reason', ['prefix' => 'theme-'.$week->key()])
<div class="after acts"><x-button>{{ __('admin.contests.set_theme') }}</x-button></div>
</div>
</form>
@endif
</li>
@endforeach
</ol>
<h3>{{ __('admin.contests.past') }}</h3>
@if ($past === [])
<x-empty :text="__('community.contest.list_empty')" />
@else
<ol class="adm-weeks" aria-label="{{ __('admin.contests.past') }}">
@foreach ($past as [$week, $summary])
<li class="acct-line"><span><a href="{{ url('/admin/contests/'.$week->key()) }}">{{ $week->label() }}</a> · {{ ContestThemes::name($summary->theme) }} · {{ __('admin.contests.states.'.$summary->state) }} · {{ trans_choice('community.contest.accepted', $summary->accepted, ['count' => Format::number($summary->accepted)]) }}</span></li>
@endforeach
</ol>
@endif
</div>
@endsection
