@use('App\Core\Data\Intel\Document')
@use('App\View\Format')
@use('App\View\When')
@inject('aboutLanguages', 'App\View\LanguageNames')
@inject('aboutLocales', 'App\Support\I18n\Locales')
@php
    $aboutDoc = isset($document) && $document instanceof Document && $document->degraded !== 'plain' ? $document : null;
    $aboutKind = $paste->encrypted ? null : ($aboutDoc?->kind->value ?? $paste->kind?->value);
    $aboutCode = $aboutKind === 'code' || ($aboutDoc !== null && $aboutDoc->view === 'code');
    $aboutLang = $paste->encrypted ? null : ($aboutDoc !== null ? $aboutDoc->lang : $paste->lang);
    $aboutLocale = $aboutLang !== null ? $aboutLocales->find($aboutLang) : null;
    $aboutWords = $aboutDoc?->stats->words;
    $aboutWho = $paste->visibility === 'public' && ! $paste->encrypted ? 'public' : $paste->visibility;
@endphp
<details id="about">
<summary>[&nbsp;{{ __('public.actions.about') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<dl class="about">
@if ($aboutKind !== null)
<dt>{{ __('public.about.type') }}</dt>
@if ($aboutCode)
<dd><bdi>{{ $aboutLanguages->name($aboutDoc?->codeLang ?? $paste->syntax) }}</bdi>@if ($paste->syntaxDetected) {{ __('public.about.found_automatically') }}@endif</dd>
@else
<dd>{{ __('public.kinds.'.$aboutKind) }}</dd>
@endif
@endif
@if ($aboutLocale !== null)
<dt>{{ __('public.about.language') }}</dt>
<dd><bdi lang="{{ $aboutLocale->lang }}">{{ $aboutLocale->native }}</bdi></dd>
@endif
@unless ($paste->encrypted)
<dt>{{ __('public.about.size') }}</dt>
<dd><bdi>{{ Format::bytes($paste->sizeBytes) }}</bdi></dd>
<dt>{{ __('public.about.lines') }}</dt>
<dd>{{ Format::number($aboutDoc?->stats->lines ?? $paste->lineCount) }}</dd>
@if ($aboutWords !== null && $aboutWords > 0)
<dt>{{ __('public.about.words') }}</dt>
<dd>{{ Format::number($aboutWords) }}</dd>
@endif
@endunless
@if ($paste->visibility === 'public' || $viewer->isOwner)
<dt>{{ __('public.about.views') }}</dt>
<dd>{{ Format::number($paste->views) }}</dd>
@endif
<dt>{{ __('public.about.posted') }}</dt>
<dd>{{ When::exact($paste->createdAt) }}</dd>
<dt>{{ __('public.about.deletes') }}</dt>
<dd>{{ $paste->expiresAt !== null ? When::exact($paste->expiresAt) : __('public.about.never') }}</dd>
<dt>{{ __('public.about.versions') }}</dt>
<dd>@if ($paste->revision > 1)<a href="{{ route('paste.history', ['id' => $paste->id]) }}" @if ($paste->encrypted) data-keep-fragment @endif>{{ Format::number($paste->revision) }}</a>@else{{ Format::number($paste->revision) }}@endif</dd>
@if ($paste->forkedFrom !== null && $paste->forkedFrom->pasteId !== null)
<dt>{{ __('public.about.copy_of') }}</dt>
<dd><a href="{{ route('paste.show', ['id' => $paste->forkedFrom->pasteId]) }}"><code>{{ $paste->forkedFrom->pasteId }}</code></a></dd>
@endif
<dt>{{ __('public.about.who') }}</dt>
<dd>{{ __('public.who.'.$aboutWho) }}</dd>
</dl>
</details>
