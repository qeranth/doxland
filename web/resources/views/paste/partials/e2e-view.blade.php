@use('App\Core\Data\PasteMeta')
@use('App\View\Format')
@php
    $e2eMode = in_array($mode, ['key', 'key_passphrase', 'passphrase'], true) ? $mode : 'v1';
    $e2eAs = isset($view) && in_array($view, ['text', 'code'], true) ? $view : null;
    $e2ePrefs = isset($codePrefs) ? $codePrefs : null;
    $e2eContent = $withContent ?? true;
    $e2eMembers = isset($paste) && $paste instanceof PasteMeta && $paste->visibility === 'crew';
@endphp
<div id="e2e-view" class="e2e-view" data-e2e-view data-e2e-mode="{{ $e2eMode }}"@isset($burn) data-e2e-burn="{{ $burn === true ? '1' : '0' }}"@endisset @if ($e2eAs !== null) data-e2e-as="{{ $e2eAs }}" @endif @if ($e2ePrefs !== null) data-wrap="{{ $e2ePrefs->wrap ? '1' : '0' }}" data-numbers="{{ $e2ePrefs->numbers ? '1' : '0' }}" @endif>
<p class="status-line" data-e2e-status role="status" aria-live="polite">{{ __('public.e2e.unlocking') }}</p>
<noscript><p class="notice notice-info">[*] {{ __('public.e2e.nojs') }}</p></noscript>
<div class="e2e-progress" data-e2e-progress hidden><span data-e2e-progress-text aria-live="polite"></span><button type="button" class="linkish" data-e2e-cancel>[&nbsp;{{ __('public.e2e.cancel') }}&nbsp;]</button></div>
<form id="e2e-unlock" class="form unlock" data-e2e-unlock hidden>
<div class="field">
<label for="e2e-pass">{{ __('public.e2e.password') }}</label>
<input type="password" id="e2e-pass" autocomplete="off" spellcheck="false" autocapitalize="off" autocorrect="off" maxlength="1024" aria-describedby="e2e-pass-hint">
<span class="hint" id="e2e-pass-hint">{{ __('public.e2e.password_hint') }}</span>
</div>
<div class="submit"><x-button :primary="true">{{ __('public.e2e.unlock') }}</x-button></div>
</form>
@if ($e2eContent)
<div class="doc" id="e2e-doc" hidden data-user-content></div>
@endif
@if ($v2 && $e2eContent)
<div class="e2e-tools" data-e2e-tools hidden>
<button type="button" class="linkish" data-e2e-copy-link>[&nbsp;{{ __('public.e2e.copy_link') }}&nbsp;]</button>
<button type="button" class="linkish" data-e2e-hide-key>[&nbsp;{{ __('public.e2e.hide_key') }}&nbsp;]</button>
@unless ($e2eMembers)
<p class="hint" data-e2e-link-warning>{{ Format::rich('public.e2e.link_warning') }}</p>
@endunless
</div>
@endif
<p class="e2e-note"><a href="{{ route('verify') }}" data-e2e-verify>[&nbsp;{{ __('public.e2e.verify') }}&nbsp;]</a> {{ __('public.e2e.verify_hint') }}</p>
</div>
<script type="application/json" id="doxland-e2e-envelope">{{ $envelope }}</script>
@if ($e2eContent)
@inject('e2eLocales', 'App\Support\I18n\Locales')
<script type="application/json" id="doxland-lang-names">@json(array_map(static fn ($locale): string => $locale->native, $e2eLocales->all()))</script>
@endif
