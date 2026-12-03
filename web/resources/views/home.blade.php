@use('App\Core\Data\PasteMeta')
@use('App\View\Format')
@use('Illuminate\Support\Facades\Vite')
@extends('layouts.site')

@push('head')
<link rel="alternate" type="application/atom+xml" title="{{ __('common.feeds.recent.title') }}" href="{{ route('feed.recent') }}">
@endpush

@section('modules', 'paste-new')

@section('content')
<p class="home-intro">{{ __('public.home.intro') }}</p>
@php
    $homeToday = data_get($today ?? null, 'paste');
@endphp
@if ($homeToday instanceof PasteMeta)
<p class="today-line meta">{{ __('public.home.today') }} "<bdi dir="auto">{{ Format::title($homeToday) }}</bdi>" <a class="act" href="{{ url('/today') }}">[&nbsp;{{ __('public.today.read') }}&nbsp;]</a></p>
@endif
<form method="post" action="{{ route('paste.store') }}" id="paste-form" class="form form-paste home-box" data-content-max="{{ $contentMax }}" data-e2e @if ($powRequired) data-pow-scope="paste" data-pow-worker="{{ Vite::asset('resources/ts/workers/pow.worker.ts') }}" data-pow-challenge="{{ $challenge?->challenge ?? '' }}" @endif>
@csrf
<x-form-token :token="$formToken ?? null" />
<input type="hidden" name="encrypted" value="0">
<input type="hidden" name="title" value="">
<input type="hidden" name="expiry" value="">
<input type="hidden" name="display" value="auto">
<input type="hidden" name="syntax" value="auto">
<input type="hidden" name="comments_enabled" value="1">
<div class="field">
<label for="content" class="sr-only">{{ __('public.home.box_label') }}</label>
<textarea id="content" name="content" class="paste-input home-input" dir="ltr" rows="8" cols="80" required spellcheck="false" autocapitalize="off" autocomplete="off" placeholder="{{ __('public.home.box_label') }}"></textarea>
</div>
@include('paste.partials.who', ['whoMode' => 'create', 'who' => 'public', 'canPrivate' => auth()->check(), 'contest' => null, 'whoErrors' => []])
<div class="submit">
<x-button :primary="true">{{ __('public.new.submit') }}</x-button>
@if ($powRequired)
<x-pow :challenge="$challenge" />
@else
<span class="status" data-form-status aria-live="polite"></span>
@endif
<a href="{{ route('paste.new') }}">{{ __('public.home.more_photos') }} <span class="nowrap">[&nbsp;{{ __('common.nav.new') }}&nbsp;]</span></a>
</div>
</form>
@if ($staffNotes !== [])
<p class="staff-notes"><span>{{ __('public.home.staff_notes') }}</span>@foreach ($staffNotes as $note) <a href="{{ route('paste.show', ['id' => $note->id]) }}" dir="auto">[&nbsp;<bdi>{{ Format::title($note) }}</bdi>&nbsp;]</a>@endforeach</p>
@endif
<div class="home-cols">
<section aria-labelledby="recent">
<h2 id="recent">{{ __('public.home.recent') }}</h2>
@if ($home->recent === [])
<x-empty :text="__('public.browse.empty')" />
@else
<x-paste-list :pastes="$home->recent" :peek="true" />
<p class="see-more"><a href="{{ url('/browse') }}">[&nbsp;{{ __('public.home.more') }}&nbsp;]</a></p>
@endif
</section>
<div>
<section aria-labelledby="trending">
<h2 id="trending">{{ __('public.home.trending') }}</h2>
@if ($home->trending === [])
<x-empty :text="__('public.trending.empty')" />
@else
<x-paste-list :pastes="$home->trending" :peek="true" :compact="true" />
<p class="see-more"><a href="{{ route('trending') }}">[&nbsp;{{ __('public.home.more') }}&nbsp;]</a></p>
@endif
</section>
@if ($home->best !== [])
<section aria-labelledby="best">
<h2 id="best">{{ __('public.home.best') }}</h2>
<x-paste-list :pastes="$home->best" :peek="true" :compact="true" />
<p class="see-more"><a href="{{ url('/best') }}">[&nbsp;{{ __('public.home.more') }}&nbsp;]</a></p>
</section>
@endif
</div>
</div>
@if ($home->contest !== null)
<p class="contest-line">{{ __('public.home.contest', ['theme' => __('community.contest.themes.'.$home->contest['theme'])]) }} <a class="act" href="{{ url('/contest') }}">[&nbsp;{{ __('public.home.contest_link') }}&nbsp;]</a></p>
@endif
@endsection
