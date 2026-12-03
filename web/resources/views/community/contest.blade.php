@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\ContestThemes')
@use('App\View\Panel\Week')
@extends('layouts.site')

@php
    $shown = Week::parse($contest->week) ?? Week::of(Carbon\CarbonImmutable::now());
    $current = Week::of(Carbon\CarbonImmutable::now());
    $theme = ContestThemes::name($contest->theme);
    $state = $contest->state;
    $mine = $contest->mine;
    $signedIn = auth()->check();
    $entries = $contest->entries;
    if ($state === 'final') {
        usort($entries, static fn ($a, $b): int => ($a->place ?? PHP_INT_MAX) <=> ($b->place ?? PHP_INT_MAX));
    }
    $enterReasons = ['age', 'banned', 'account', 'activity', 'limit'];
    $voteReasons = ['age', 'activity', 'own', 'banned', 'account', 'limit'];
    $reason = is_string($mine->reason) ? $mine->reason : null;
    $headline = __('community.contest.title').' · '.$shown->label();
@endphp

@section('title', $headline)

@section('content')
<div class="panel cm-page cm-contest">
<h2>{{ __('community.contest.title') }} <span class="meta">· {{ $shown->label() }}@if ($state !== 'entry' && $state !== 'scheduled') · {{ __('community.contest.states.'.$state) }}@endif</span></h2>
<p class="cm-theme">{{ __('community.contest.theme', ['theme' => $theme]) }}</p>
@switch ($state)
@case('scheduled')
<p>{{ Format::rich('community.contest.upcoming', ['when' => When::html($contest->opensAt, true)]) }}</p>
<p class="hint">{{ __('community.contest.schedule') }}</p>
@break
@case('entry')
<p>{{ Format::rich('community.contest.entry_rules', ['when' => When::html($contest->entryClosesAt, true)]) }}</p>
<p class="hint">{{ __('community.contest.schedule') }}</p>
@if (! $signedIn)
<p class="actions"><a href="{{ route('login.back', ['path' => 'contest/'.$shown->key()]) }}">[&nbsp;{{ __('community.contest.sign_in') }}&nbsp;]</a></p>
@elseif ($mine->entry !== null)
@include('community.partials.my-entry', ['entry' => $mine->entry, 'entries' => $entries, 'week' => $shown->key()])
@elseif ($mine->canEnter)
<p class="actions"><a class="btn primary" href="{{ route('contest.enter', ['week' => $shown->key()]) }}">[&nbsp;{{ __('community.contest.enter') }}&nbsp;]</a></p>
@elseif ($reason !== null && in_array($reason, $enterReasons, true))
<p class="meta">{{ __('community.contest.cannot_enter.'.$reason) }}</p>
@endif
@break
@case('voting')
<p>{{ Format::rich('community.contest.voting', ['when' => When::html($contest->votingClosesAt, true)]) }}</p>
<p class="hint">{{ __('community.contest.vote_intro') }}</p>
@if (! $signedIn)
<p class="actions"><a href="{{ route('login.back', ['path' => 'contest/'.$shown->key()]) }}">[&nbsp;{{ __('community.contest.sign_in') }}&nbsp;]</a></p>
@elseif (! $mine->canVote && $mine->vote === null && $reason !== null && in_array($reason, $voteReasons, true))
<p class="meta">{{ __('community.contest.cannot_vote.'.$reason) }}</p>
@endif
@if ($mine->vote !== null)
<form method="post" action="{{ route('contest.vote', ['week' => $shown->key()]) }}" class="inline-act">@csrf<input type="hidden" name="entry" value="none"><button type="submit" class="linkish">[&nbsp;{{ __('community.contest.take_back') }}&nbsp;]</button></form>
@endif
@break
@case('counting')
<p>{{ Format::rich('community.contest.counting', ['time' => When::html($contest->finalAt, true)]) }}</p>
@break
@endswitch

@if ($entries === [])
<x-empty :text="__('community.contest.no_entries')" :action="$state === 'entry' && $mine->canEnter ? ['label' => __('community.contest.enter'), 'url' => route('contest.enter', ['week' => $shown->key()])] : null" />
@else
<h3>@if ($state === 'final'){{ __('community.contest.results') }}@elseif ($state === 'entry'){{ __('community.contest.entries', ['count' => Format::number($contest->accepted)]) }}@else{{ __('community.contest.gallery') }}@endif</h3>
<ol class="cm-gallery" aria-label="{{ __('community.contest.gallery') }}">
@foreach ($entries as $entry)
@include('community.partials.art', ['entry' => $entry, 'voting' => $state === 'voting', 'vote' => $mine->vote, 'canVote' => $mine->canVote, 'ownEntry' => $mine->entry?->pasteId, 'week' => $shown->key()])
@endforeach
</ol>
@endif

<p class="cm-weeks">
<a href="{{ route('contest.week', ['week' => $shown->previous()->key()]) }}">[&nbsp;{{ __('community.contest.previous', ['week' => Format::number($shown->previous()->number)]) }}&nbsp;]</a>
<a href="{{ route('contests') }}">[&nbsp;{{ __('community.contest.all') }}&nbsp;]</a>
@if ($shown->key() !== $current->key() && ! $shown->next()->startsAfter(Carbon\CarbonImmutable::now()))
<a href="{{ $shown->next()->key() === $current->key() ? route('contest') : route('contest.week', ['week' => $shown->next()->key()]) }}">[&nbsp;{{ __('community.contest.next', ['week' => Format::number($shown->next()->number)]) }}&nbsp;]</a>
@endif
</p>
</div>
@endsection
