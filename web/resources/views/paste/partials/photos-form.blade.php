@use('App\View\Format')
@php
    $photosForm = isset($photos) && is_array($photos) ? $photos : null;
    $photosWorld = in_array($photosForm['world'] ?? null, ['e2e', 'public'], true) ? $photosForm['world'] : 'e2e';
    $photosMax = is_int($photosForm['max'] ?? null) && $photosForm['max'] >= 1 && $photosForm['max'] <= 32 ? $photosForm['max'] : null;
    $photosStart = is_string($photosForm['start_url'] ?? null) ? $photosForm['start_url'] : null;
    $photosLeft = is_array($photosForm['allowance'] ?? null) ? $photosForm['allowance'] : [];
    $photosSlotsLeft = is_int($photosLeft['e2e'] ?? null) && $photosLeft['e2e'] >= 0 ? $photosLeft['e2e'] : null;
    $photosPublicLeft = is_int($photosLeft['public'] ?? null) && $photosLeft['public'] >= 0 ? $photosLeft['public'] : null;
    $photosPublicOff = ($photosForm['public_off'] ?? true) !== false;
    $photosGuest = ($guest ?? false) === true;
@endphp
@if ($photosGuest)
<fieldset class="photos">
<legend>{{ __('public.photos.title') }}</legend>
<p class="hint">{{ __('public.photos.guest') }} <a class="act" href="{{ route('login.back', ['path' => 'new']) }}">[&nbsp;{{ __('common.nav.login') }}&nbsp;]</a></p>
</fieldset>
@elseif ($photosMax !== null && $photosStart !== null)
<fieldset class="photos" id="photos" data-photos data-world="{{ $photosWorld }}" data-max="{{ $photosMax }}" data-start-url="{{ $photosStart }}" data-guest="0" data-public-off="{{ $photosPublicOff ? '1' : '0' }}" @if ($photosSlotsLeft !== null) data-slots-left="{{ $photosSlotsLeft }}" @endif @if ($photosPublicLeft !== null) data-photos-left="{{ $photosPublicLeft }}" @endif>
<legend>{{ __('public.photos.title') }}</legend>
<noscript><p class="hint">{{ __('public.photos.nojs') }}</p></noscript>
<div class="ph-ui js-only">
<input type="file" class="sr-only" accept="image/jpeg,image/png,image/webp,image/gif" multiple tabindex="-1" data-photos-input>
<button type="button" class="ph-zone" data-photos-add><span class="ph-zone-l">[&nbsp;{{ __('public.photos.zone') }}&nbsp;]</span><span class="ph-zone-h">{{ __('public.photos.zone_hint', ['max' => Format::number($photosMax)]) }}</span></button>
<ul class="ph-tiles" aria-label="{{ __('public.photos.title') }}"></ul>
<div class="field ph-describe">
<label for="photo-alt" data-photos-alt-label></label>
<input type="text" id="photo-alt" maxlength="280" autocomplete="off" dir="auto" aria-describedby="photo-alt-hint" data-photos-alt>
<span class="hint" id="photo-alt-hint">{{ __('public.photos.describe_hint') }}</span>
</div>
<p class="ph-status" data-photos-status role="status" aria-live="polite"></p>
<p class="ph-summary" data-photos-summary></p>
@if ($photosPublicOff)
<div role="status"><p class="hint" data-photos-public-off hidden>{{ __('public.photos.public_off') }} <button type="button" class="linkish" data-photos-use-link>[&nbsp;{{ __('public.photos.use_link') }}&nbsp;]</button></p></div>
@endif
</div>
</fieldset>
@endif
