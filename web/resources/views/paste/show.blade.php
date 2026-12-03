@use('App\View\Format')
@use('App\View\Me')
@use('App\View\PasteActions')
@use('Illuminate\Support\HtmlString')
@extends('layouts.site')
@php
    $v2 = $paste->encrypted && $paste->e2e !== null;
    $ephemeral = $paste->isEphemeral();
    $graceRead = $burned && $grantSeconds !== null;
    $graceSeconds = Format::number(max(0, (int) $grantSeconds));
    $left = max(0, (int) $paste->viewsLeft);
    $pageTitle = $paste->encrypted ? __('public.e2e.untitled_wait') : Format::title($paste);
    $actions = PasteActions::for($paste, $viewer, $document, $view, $graceRead);
    $longPaste = ! $paste->encrypted && $paste->lineCount > 60;
    $reactionCan = $reactions !== null && $canReact && ! $viewer->isOwner;
    $showReactions = $reactions !== null && ! $graceRead;
    $showNext = $discoverable && $hasNext && ! $graceRead;
    $showRandom = $discoverable && ! $graceRead;
    $pasteCrew = isset($crewLine) && is_array($crewLine) && is_string($crewLine['tag'] ?? null) && preg_match('/\A[a-z][a-z0-9]{1,4}\z/', $crewLine['tag']) === 1 ? $crewLine : null;
    $pasteVault = ($vault ?? null) instanceof HtmlString && $viewer->isOwner && $paste->encrypted ? $vault : null;
    $pasteCrewKey = ($crewKey ?? null) instanceof HtmlString ? $crewKey : null;
@endphp

@section('title', $pageTitle)
@if ($noindex)
@section('robots', 'noindex, nofollow')
@elseif ($canonical !== null)
@section('robots', 'noindex, follow')
@endif
@if ($canonical !== null)
@section('canonical', $canonical)
@endif

@section('modules', 'paste-view')

@section('content')
<article class="paste" aria-labelledby="paste-title">
@if ($graceRead)
@if ($paste->burnAfterRead)
<x-notice type="info">{{ __('public.show.burned', ['seconds' => $graceSeconds]) }}</x-notice>
@elseif ($left > 0)
<x-notice type="info">{{ trans_choice('public.limit.left', $left, ['count' => Format::number($left), 'seconds' => $graceSeconds]) }}</x-notice>
@else
<x-notice type="info">{{ __('public.limit.last', ['seconds' => $graceSeconds]) }}</x-notice>
@endif
@elseif ($ephemeral && $viewer->isOwner)
<x-notice type="info">{{ __('public.limit.owner') }}</x-notice>
@endif
@if ($paste->status === 'hidden')
<x-notice type="info">{{ __('public.show.hidden') }}@if ($appeal === null && $appealable) <a href="{{ route('paste.appeal', ['id' => $paste->id]) }}">[&nbsp;{{ __('public.show.appeal') }}&nbsp;]</a>@endif</x-notice>
@elseif ($paste->status === 'removed')
<x-notice type="error">{{ __('public.show.removed_owner') }}@if ($appeal === null && $appealable) <a href="{{ route('paste.appeal', ['id' => $paste->id]) }}">[&nbsp;{{ __('public.show.appeal') }}&nbsp;]</a>@endif</x-notice>
@endif
@if ($appeal !== null)
@include('paste.partials.appeal-state', ['appeal' => $appeal, 'offer' => $appealable])
@endif
@if ($viewer->isOwner && ! $paste->isProtected() && $paste->status === 'active' && ! $discoverable && $paste->purpose === null)
<x-notice type="info">{{ __('public.show.not_listed_yet') }}</x-notice>
@endif
<h2 id="paste-title">@if ($paste->encrypted)<bdi data-e2e-title>{{ __('public.e2e.untitled_wait') }}</bdi>@else<bdi>{{ Format::title($paste) }}</bdi>@endif</h2>
@include('paste.partials.meta', ['document' => $document])
@if ($pasteCrew !== null)
<p class="meta crew-line"><a class="crew-tag" href="{{ url('/crew/'.$pasteCrew['tag']) }}" dir="ltr" aria-label="{{ __('common.names.crew_label', ['tag' => mb_strtoupper($pasteCrew['tag'])]) }}">&lt;{{ mb_strtoupper($pasteCrew['tag']) }}&gt;</a>@if (($pasteCrew['mode'] ?? null) === 'members') · {{ __('public.crew.members_only') }}@endif</p>
@endif
@if ($pasteVault !== null)
<p class="meta" data-vault-note hidden>{{ __('public.e2e.from_keyring') }}</p>
<script type="application/json" id="doxland-vault">{{ $pasteVault }}</script>
@include('account.partials.keyring-island')
@endif
@if ($pasteCrewKey !== null)
<script type="application/json" id="doxland-crew-key">{{ $pasteCrewKey }}</script>
@if ($pasteVault === null)
@include('account.partials.keyring-island')
@endif
@endif
@if ($document !== null)
@include('paste.partials.observations', ['document' => $document])
@endif
@if ($longPaste)
@include('paste.partials.actions', ['top' => true])
@endif
@if ($envelope !== null)
@include('paste.partials.e2e-view', ['v2' => $v2, 'mode' => $v2 ? $paste->e2e->mode : 'v1', 'burn' => $paste->burnAfterRead])
@else
@include('paste.partials.document', ['lineCount' => $paste->lineCount, 'kind' => $paste->kind?->value])
@endif
@unless ($graceRead)
@include('paste.partials.photos')
@endunless
@include('paste.partials.actions', ['top' => false])
@unless ($graceRead)
@include('paste.partials.about')
@endunless
@if ($showReactions || $showNext || $showRandom)
<div class="react-row">
@if ($showReactions)
<x-reactions :target="'paste:'.$paste->id" :url="url('/p/'.$paste->id.'/react')" :counts="$reactions->counts" :mine="$reactions->mine" :can="$reactionCan" :premium="$reactionCan && Me::premium()" :sign-in="auth()->guest()" :back="'p/'.$paste->id" />
@endif
@if ($showNext || $showRandom)
<p class="next">@if ($showNext)<a href="{{ url('/p/'.$paste->id.'/next') }}" data-next rel="next">[&nbsp;{{ __('public.actions.next') }}&nbsp;]</a>@endif @if ($showRandom)<a class="next-random" href="{{ url('/random') }}">[&nbsp;<span class="wide-only">{{ __('public.actions.random') }}</span><span class="phone-only">{{ __('public.paste.random_short') }}</span>&nbsp;]</a>@endif</p>
@endif
</div>
@endif
@if ($discoverable && $similar !== [] && ! $graceRead)
<section class="similar" aria-labelledby="similar-title">
<h2 id="similar-title">{{ __('public.similar.title') }}</h2>
<x-paste-list :pastes="$similar" :peek="true" :compact="true" />
</section>
@endif
@if ($comments !== null)
@include('paste.partials.comments', ['withForm' => true, 'canReact' => $canReact, 'premiumReactions' => $canReact && Me::premium()])
@endif
</article>
@endsection
