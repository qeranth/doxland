@use('App\View\Format')
@extends('layouts.site')

@section('title', __('account.showcase.title'))

@section('modules', 'account')

@php
    $elite = $rank === 'elite';
    $bioState = is_array($bio) && is_string($bio['state'] ?? null) ? $bio['state'] : 'none';
    $bioText = is_array($bio) && is_string($bio['text'] ?? null) ? $bio['text'] : '';
    $bannerState = $banner?->state ?? 'none';
    $bannerText = $banner?->text ?? '';
    $states = ['none', 'pending', 'shown', 'held', 'hidden'];
    $bioState = in_array($bioState, $states, true) ? $bioState : 'none';
    $bannerState = in_array($bannerState, $states, true) ? $bannerState : 'none';
    $bannerErrors = $errors->getBag('banner');
    $bannerFailed = $bannerErrors->any();
    $bioDraft = $bannerFailed ? null : old('content');
    $bannerDraft = $bannerFailed ? old('content') : null;
    $options = [];
    foreach ([...$pins, ...$candidates] as $paste) {
        $options[$paste->id] ??= $paste;
    }
    $chosen = [];
    foreach (range(1, 5) as $slot) {
        $previous = old('pin_'.$slot);
        $chosen[$slot] = is_string($previous) ? $previous : ($pins[$slot - 1]->id ?? '');
    }
    $kept = (! $canBanner && $bannerState !== 'none') || (! $elite && ($bioState !== 'none' || $pins !== []));
@endphp

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'profile'])
<h3>{{ __('account.showcase.title') }}</h3>
<p class="hint">{{ __('account.showcase.intro') }}</p>

<section class="acct-section" aria-labelledby="banner-title">
<h3 id="banner-title">{{ __('account.showcase.banner') }}</h3>
@if (! $canBanner)
<p class="meta">{{ __('account.showcase.banner_rank') }}</p>
@else
@if ($bannerState !== 'none')
<p class="acct-line">{{ __('account.showcase.state', ['state' => __('account.showcase.bio_states.'.$bannerState)]) }}</p>
@if (in_array($bannerState, ['pending', 'held', 'hidden'], true))
<p class="hint">{{ __('account.showcase.bio_state_hints.'.$bannerState) }}</p>
@endif
@endif
<details class="more acct-maker" data-banner-tool>
<summary>[&nbsp;{{ __('account.showcase.banner_maker') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<noscript><p class="hint">{{ __('account.showcase.banner_nojs') }}</p></noscript>
<div class="fields">
<label for="banner-words">{{ __('account.showcase.banner_words') }}</label>
<div class="ctl"><input type="text" id="banner-words" maxlength="24" autocomplete="off" spellcheck="false" dir="ltr" data-banner-words></div>
<span class="label" id="banner-font-label">{{ __('account.showcase.banner_font') }}</span>
<div class="ctl acct-fonts" role="radiogroup" aria-labelledby="banner-font-label">
@foreach (['block', 'slab', 'small', 'thin'] as $font)
<label class="check"><input type="radio" name="banner_font" value="{{ $font }}" data-banner-font @checked($font === 'block')>{{ __('public.tools.banner.fonts.'.$font) }}</label>
@endforeach
</div>
</div>
<pre class="acct-banner-preview" id="banner-preview" dir="ltr" tabindex="0" role="region" aria-label="{{ __('account.showcase.banner_maker') }}" data-banner-preview></pre>
<p class="hint" data-banner-status aria-live="polite"></p>
<p class="actions"><button type="button" class="linkish" data-banner-insert data-banner-source="#banner-preview" data-banner-target="#banner-content" hidden>[&nbsp;{{ __('account.showcase.banner_insert') }}&nbsp;]</button></p>
</div>
</details>
<form method="post" action="{{ route('account.showcase.banner') }}" class="pform acct-banner-form">
@csrf
<x-form-token :token="$bannerToken" />
<textarea id="banner-content" name="content" rows="12" cols="80" maxlength="1200" required dir="ltr" spellcheck="false" autocomplete="off" class="acct-banner-input" aria-labelledby="banner-title" aria-describedby="banner-hint @if ($bannerErrors->has('content')) banner-error @endif" @if ($bannerErrors->has('content')) aria-invalid="true" @endif>{{ is_string($bannerDraft) ? $bannerDraft : $bannerText }}</textarea>
<x-field-error id="banner-error" :messages="$bannerErrors->get('content')" />
@foreach ($bannerErrors->get('form_token') as $message)
<x-notice type="error">{{ $message }}</x-notice>
@endforeach
<p class="hint" id="banner-hint">{{ __('account.showcase.banner_hint') }}</p>
<div class="acts"><x-button primary>{{ __('account.showcase.banner_save') }}</x-button></div>
</form>
@if ($bannerState !== 'none')
<form method="post" action="{{ route('account.showcase.banner.delete') }}" class="pform">
@csrf
<div class="acts"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('account.showcase.banner_remove_confirm') }}</label><x-button>{{ __('account.showcase.banner_remove') }}</x-button></div>
</form>
@endif
@endif
</section>

<section class="acct-section" aria-labelledby="bio-title">
<h3 id="bio-title">{{ __('account.showcase.bio') }}</h3>
@if (! $elite)
<p class="meta">{{ __('account.showcase.bio_rank') }}</p>
@else
@if ($bioState !== 'none')
<p class="acct-line">{{ __('account.showcase.state', ['state' => __('account.showcase.bio_states.'.$bioState)]) }}</p>
@if (in_array($bioState, ['pending', 'held', 'hidden'], true))
<p class="hint">{{ __('account.showcase.bio_state_hints.'.$bioState) }}</p>
@endif
@endif
<form method="post" action="{{ route('account.showcase.bio') }}" class="pform">
@csrf
<x-form-token :token="$bioToken" />
<div class="fields">
<label for="bio-content">{{ __('account.showcase.bio') }}</label>
<div class="ctl">
<textarea id="bio-content" name="content" rows="6" maxlength="500" required dir="auto" spellcheck="true" autocomplete="off" data-remaining aria-describedby="bio-hint @if ($errors->has('content')) bio-error @endif" @if ($errors->has('content')) aria-invalid="true" @endif>{{ is_string($bioDraft) ? $bioDraft : $bioText }}</textarea>
<x-field-error id="bio-error" :messages="$errors->get('content')" />
<span class="hint" id="bio-hint">{{ __('account.showcase.bio_hint') }}</span>
</div>
<div class="after acts"><x-button>{{ __('account.showcase.bio_save') }}</x-button></div>
</div>
@foreach ($errors->get('form_token') as $message)
<x-notice type="error">{{ $message }}</x-notice>
@endforeach
</form>
@if ($bioState !== 'none')
<form method="post" action="{{ route('account.showcase.bio.delete') }}" class="pform">
@csrf
<div class="acts"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('account.showcase.bio_delete_confirm') }}</label><x-button>{{ __('account.showcase.bio_delete') }}</x-button></div>
</form>
@endif
@endif
</section>

@if ($elite)
<section class="acct-section" aria-labelledby="pins-title">
<h3 id="pins-title">{{ __('account.showcase.pins') }}</h3>
@if ($options === [])
<x-empty :text="__('account.showcase.no_candidates')" />
@else
<p class="hint">{{ __('account.showcase.pins_hint') }}</p>
<form method="post" action="{{ route('account.showcase.pins') }}" class="pform">
@csrf
@foreach ($errors->get('pins') as $message)
<x-notice type="error">{{ $message }}</x-notice>
@endforeach
<div class="fields">
@foreach (range(1, 5) as $slot)
<label for="pin-{{ $slot }}">{{ __('account.showcase.pin', ['number' => Format::number($slot)]) }}</label>
<div class="ctl">
<span class="select"><select id="pin-{{ $slot }}" name="pin_{{ $slot }}" @if ($errors->has('pin_'.$slot)) aria-invalid="true" aria-describedby="pin-{{ $slot }}-error" @endif>
<option value="">{{ __('account.showcase.pin_none') }}</option>
@foreach ($options as $id => $paste)
<option value="{{ $id }}" dir="auto" @selected($chosen[$slot] === $id)>{{ Format::title($paste) }} · {{ $id }}</option>
@endforeach
</select></span>
<x-field-error id="pin-{{ $slot }}-error" :messages="$errors->get('pin_'.$slot)" />
</div>
@endforeach
<div class="after acts"><x-button>{{ __('account.showcase.pins_save') }}</x-button></div>
</div>
</form>
@endif
</section>
@endif
@if (! $elite)
@if ($kept)
<p class="hint">{{ __('account.showcase.kept') }}</p>
@endif
<p class="actions"><a href="{{ route('ranks') }}">[&nbsp;{{ __('account.showcase.see_ranks') }}&nbsp;]</a></p>
@endif
</div>
@endsection
