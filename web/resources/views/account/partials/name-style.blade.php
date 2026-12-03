@use('App\View\NameRef')
@use('App\View\NameStyles')
@use('App\View\Panel\Identity')
@php
    $styleData = isset($style) && is_array($style) ? $style : null;
    $styleColours = array_values(array_filter(is_array($styleData['colours'] ?? null) ? $styleData['colours'] : [], static fn (mixed $code): bool => is_string($code) && (in_array($code, NameStyles::COLOURS, true) || NameStyles::twoTone($code))));
    $styleEffects = array_values(array_filter(is_array($styleData['effects'] ?? null) ? $styleData['effects'] : [], static fn (mixed $code): bool => is_string($code) && in_array($code, NameStyles::EFFECTS, true)));
    $styleColour = is_string($styleData['colour'] ?? null) && in_array($styleData['colour'], $styleColours, true) ? $styleData['colour'] : null;
    $styleEffect = is_string($styleData['effect'] ?? null) && in_array($styleData['effect'], $styleEffects, true) ? $styleData['effect'] : 'none';
    $styleMe = Identity::of(request());
    $styleStaff = $styleMe === null || $styleMe->staff;
    $stylePreview = $styleMe !== null ? NameRef::from(['username' => $styleMe->username, 'rank' => $styleMe->rank, 'style' => ['colour' => $styleColour, 'effect' => $styleEffect]]) : null;
@endphp
@if ($styleData !== null && ! $styleStaff)
@if (($styleData['locked'] ?? true) !== false || $styleColours === [] || $styleEffects === [])
<div class="after"><span class="hint">{{ __('account.style.locked') }} <a class="act" href="{{ route('ranks') }}">[&nbsp;{{ __('account.style.see_ranks') }}&nbsp;]</a></span></div>
@else
<label for="style-colour">{{ __('account.style.colour') }}</label>
<div class="ctl">
<span class="select"><select id="style-colour" name="colour" data-style-preview="colour" @if ($errors->has('colour') || $errors->has('style')) aria-invalid="true" aria-describedby="style-colour-error" @endif>
<option value="" @selected($styleColour === null)>{{ __('common.names.colours.default') }}</option>
@foreach ($styleColours as $styleCode)
<option value="{{ $styleCode }}" @selected($styleColour === $styleCode)>{{ __('common.names.colours.'.$styleCode) }}</option>
@endforeach
</select></span>
<x-field-error id="style-colour-error" :messages="[...$errors->get('colour'), ...$errors->get('style')]" />
</div>
<label for="style-effect">{{ __('account.style.effect') }}</label>
<div class="ctl">
<span class="select"><select id="style-effect" name="effect" data-style-preview="effect" @if ($errors->has('effect')) aria-invalid="true" aria-describedby="style-effect-error" @endif>
@foreach ($styleEffects as $styleCode)
<option value="{{ $styleCode }}" @selected($styleEffect === $styleCode)>{{ __('common.names.effects.'.$styleCode) }}</option>
@endforeach
</select></span>
<x-field-error id="style-effect-error" :messages="$errors->get('effect')" />
</div>
@if ($stylePreview !== null)
<div class="after"><p class="style-preview"><span class="meta">{{ __('account.style.preview') }}</span> <span data-style-target><x-name :user="$stylePreview" context="profile" :link="false" /></span></p></div>
@endif
@endif
@endif
