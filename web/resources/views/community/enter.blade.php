@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\ContestThemes')
@use('App\View\Panel\Week')
@extends('layouts.site')

@php
    $shown = Week::parse($contest->week) ?? Week::of(Carbon\CarbonImmutable::now());
    $current = $contest->mine->entry;
@endphp

@section('title', __('community.contest.enter_title'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="panel cm-page cm-contest">
<h2>{{ __('community.contest.enter_title') }} <span class="meta">· {{ $shown->label() }}</span></h2>
<p class="cm-theme">{{ __('community.contest.theme', ['theme' => ContestThemes::name($contest->theme)]) }}</p>
<p>{{ Format::rich('community.contest.entry_rules', ['when' => When::html($contest->entryClosesAt, true)]) }}</p>
@foreach (['paste_id', 'entry'] as $field)
@if ($errors->has($field))
<x-notice type="error" id="entry-error">{{ $errors->first($field) }}</x-notice>
@endif
@endforeach
@if ($current !== null)
@include('community.partials.my-entry', ['entry' => $current, 'entries' => $contest->entries, 'week' => $shown->key()])
@else
<p class="hint">{{ __('community.contest.enter_intro') }}</p>
@if ($candidates === [])
<x-empty :text="__('community.contest.no_candidates')" />
@else
<form method="post" action="{{ route('contest.enter.store', ['week' => $shown->key()]) }}" class="pform">
@csrf
<fieldset class="cm-choices" @if ($errors->has('paste_id')) aria-describedby="entry-error" @endif>
<legend class="sr-only">{{ __('community.contest.enter_intro') }}</legend>
@foreach ($candidates as $index => $paste)
<label class="cm-choice"><input type="radio" name="paste_id" value="{{ $paste->id }}" required @checked(old('paste_id') === $paste->id || ($index === 0 && ! is_string(old('paste_id'))))><span><bdi dir="auto">{{ Format::title($paste) === '' ? __('community.inbox.untitled') : Format::title($paste) }}</bdi> <span class="meta">· {{ When::html($paste->createdAt) }} · {{ trans_choice('account.pastes.lines', $paste->lineCount, ['count' => Format::number($paste->lineCount)]) }}</span></span></label>
@endforeach
</fieldset>
<div class="acts"><x-button primary>{{ __('community.contest.enter_this') }}</x-button></div>
</form>
@endif
<form method="post" action="{{ route('contest.enter.store', ['week' => $shown->key()]) }}" class="inline-act">@csrf<input type="hidden" name="new" value="1"><button type="submit" class="linkish">[&nbsp;{{ __('community.contest.new_entry') }}&nbsp;]</button></form>
@endif
<p class="actions"><a href="{{ route('contest.week', ['week' => $shown->key()]) }}">[&nbsp;{{ __('community.contest.title') }}&nbsp;]</a></p>
</div>
@endsection
