@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\ContestThemes')
@use('App\View\Panel\Week')
@use('Illuminate\Support\HtmlString')
@extends('layouts.site')

@php
    $week = Week::parse($contest->week);
    $key = $week?->key() ?? $contest->week;
    $final = $contest->state === 'final';
    $groups = [];
    foreach ($held as $vote) {
        $groups[$vote['group']][] = $vote;
    }
    ksort($groups);
@endphp

@section('title', ($week?->label() ?? $contest->week).' - '.__('admin.contests.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'contests'])
<h3>{{ $week?->label() ?? $contest->week }} <span class="meta">· {{ __('community.contest.theme', ['theme' => ContestThemes::name($contest->theme)]) }} · {{ __('admin.contests.states.'.$contest->state) }}</span></h3>
<p class="actions"><a href="{{ url('/admin/contests') }}">[&nbsp;{{ __('admin.contests.title') }}&nbsp;]</a> @if ($week !== null)<a href="{{ route('contest.week', ['week' => $key]) }}">[&nbsp;{{ __('community.contest.title') }}&nbsp;]</a>@endif</p>
@if ($final)
<p class="meta">{{ __('admin.contests.final_locked') }}</p>
@endif

<h3>{{ __('admin.contests.held') }} ({{ Format::number(count($held)) }})</h3>
<p class="hint">{{ __('admin.contests.held_hint') }}</p>
@if ($groups === [])
<p class="meta">{{ __('admin.contests.no_held') }}</p>
@else
@foreach ($groups as $group => $votes)
<form method="post" action="{{ url('/admin/contests/'.$key.'/votes/release') }}" class="pform adm-group">
@csrf
<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>
<fieldset>
<legend><h4>{{ __('admin.contests.group', ['n' => Format::number($group)]) }}</h4></legend>
@foreach ($votes as $vote)
<label class="check"><input type="checkbox" name="votes[]" value="{{ $vote['id'] }}" checked @disabled($final)>{{ Format::rich('admin.contests.vote_line', ['voter' => new HtmlString($vote['username'] !== null ? '<bdi>'.e($vote['username']).'</bdi>' : e(__('community.inbox.deleted_account'))), 'paste' => new HtmlString('<code>'.e($vote['pasteId']).'</code>'), 'when' => When::html($vote['castAt'])]) }}</label>
@endforeach
</fieldset>
@unless ($final)
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'group-'.$group])
<div class="after acts"><x-button formaction="{{ url('/admin/contests/'.$key.'/votes/release') }}">{{ __('admin.contests.release') }}</x-button><x-button danger formaction="{{ url('/admin/contests/'.$key.'/votes/void') }}">{{ __('admin.contests.void') }}</x-button></div>
</div>
@endunless
</form>
@endforeach
@endif

<h3>{{ __('admin.contests.entries') }} ({{ Format::number(count($entries)) }})</h3>
@if ($entries === [])
<p class="meta">{{ __('admin.contests.no_entries') }}</p>
@else
<ol class="adm-entries" aria-label="{{ __('admin.contests.entries') }}">
@foreach ($entries as $entry)
@php
    $state = $entry['state'];
@endphp
<li>
<p class="acct-ptitle"><a href="{{ route('admin.pastes.show', ['id' => $entry['pasteId']]) }}"><code>{{ $entry['pasteId'] }}</code></a></p>
<p class="acct-pmeta">@if ($entry['username'] !== null)<x-name :name="$entry['username']" context="admin" />@else{{ __('community.inbox.deleted_account') }}@endif · {{ When::html($entry['enteredAt']) }} · <span @class(['tag-danger' => in_array($state, ['rejected', 'disqualified'], true)])>{{ __('admin.contests.entry_states.'.$state) }}</span> · {{ trans_choice('community.contest.votes', $entry['votes'], ['count' => Format::number($entry['votes'])]) }}@if ($entry['place'] !== null) · {{ __('community.contest.place', ['place' => Format::number($entry['place'])]) }}@endif</p>
@if (! $final && in_array($state, ['accepted', 'pending', 'disqualified'], true))
<form method="post" action="{{ url('/admin/contests/'.$key.'/entries/'.rawurlencode($entry['pasteId']).'/'.($state === 'disqualified' ? 'requalify' : 'disqualify')) }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'entry-'.$loop->iteration])
<div class="after acts">@if ($state === 'disqualified')<x-button>{{ __('admin.contests.requalify') }}</x-button>@else<x-button danger>{{ __('admin.contests.disqualify') }}</x-button>@endif</div>
</div>
</form>
@endif
</li>
@endforeach
</ol>
@endif
</div>
@endsection
