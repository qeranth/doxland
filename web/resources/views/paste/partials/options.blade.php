@use('App\View\Format')
@php
    $optEdit = ($optionsMode ?? 'create') === 'edit';
    $optProtected = ($optionsProtected ?? false) === true;
    $optDisplay = in_array($values['display'] ?? null, $displays, true) ? $values['display'] : 'auto';
    $optSyntax = is_string($values['syntax'] ?? null) ? $values['syntax'] : 'auto';
    $optExpiry = is_string($values['expiry'] ?? null) ? $values['expiry'] : ($optEdit ? 'keep' : null);
    $optBurn = ($values['burn_after_read'] ?? false) === true;
    $optViews = is_string($values['max_views'] ?? null) && $values['max_views'] !== '' ? $values['max_views'] : null;
    $optComments = ($values['comments_enabled'] ?? true) === true;
    $optErrors = array_values(array_intersect(array_keys($fieldErrors), ['expiry', 'display', 'syntax', 'max_views', 'burn_after_read', 'comments_enabled', 'message']));
    $optOpen = $optErrors !== [] || $optBurn || $optViews !== null || ! $optComments || $optDisplay !== 'auto' || ! in_array($optSyntax, ['auto', 'text'], true) || ($optEdit && ($values['message'] ?? '') !== '');
@endphp
<details class="more" id="options" @if ($optOpen) open @endif>
<summary>[&nbsp;{{ __('public.new.more') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body opts-grid">
<div>
<div class="field">
<label for="expiry">{{ __('public.new.fields.expiry') }}</label>
<span class="select"><select id="expiry" name="expiry" @if ($messages('expiry') !== []) aria-invalid="true" aria-describedby="expiry-error" @endif>
@if ($optEdit)
<option value="keep" @selected($optExpiry === 'keep')>{{ __('public.edit.keep') }}</option>
@endif
@foreach ($expiries as $expiry)
@if ($expiry !== 'keep')
<option value="{{ $expiry }}" @selected($optExpiry === $expiry)>{{ __('public.expiry.'.$expiry) }}</option>
@endif
@endforeach
</select></span>
<x-field-error id="expiry-error" :messages="$messages('expiry')" />
</div>
<fieldset class="radios field">
<legend>{{ __('public.new.fields.display') }}</legend>
@foreach ($displays as $display)
<label class="check"><input type="radio" @if ($optProtected) data-e2e-display @else name="display" @endif value="{{ $display }}" @checked($optDisplay === $display) @if ($loop->first) id="display" @endif>{{ __('public.new.fields.display_'.$display) }}</label>
@endforeach
<x-field-error id="display-error" :messages="$messages('display')" />
</fieldset>
<div class="field">
<label for="syntax">{{ __('public.new.fields.syntax') }}</label>
<span class="select"><select id="syntax" @if ($optProtected) data-e2e-syntax @else name="syntax" @endif @if ($messages('syntax') !== []) aria-invalid="true" aria-describedby="syntax-error" @endif>
@foreach ($syntaxes as $syntaxId => $syntaxName)
<option value="{{ $syntaxId }}" @selected($optSyntax === $syntaxId)>{{ $syntaxName }}</option>
@endforeach
</select></span>
<x-field-error id="syntax-error" :messages="$messages('syntax')" />
</div>
</div>
<div>
@unless ($optEdit)
<div class="checks">
<label class="check"><input type="checkbox" name="burn_after_read" value="1" data-protect disabled @checked($optBurn)>{{ __('public.new.fields.burn_after_read') }}</label>
<label class="check"><input type="checkbox" id="limit-views" data-protect="views" disabled aria-controls="views-row" @checked($optViews !== null)>{{ __('public.new.fields.max_views') }}</label>
<div class="pw-fields" id="views-row" data-views-row @if ($optViews === null) hidden @endif>
<label for="max_views" class="sr-only">{{ __('public.new.fields.max_views') }}</label>
<input type="number" id="max_views" name="max_views" value="{{ $optViews ?? '5' }}" min="1" max="1000" step="1" inputmode="numeric" disabled aria-describedby="max_views-hint @if ($messages('max_views') !== []) max_views-error @endif" @if ($messages('max_views') !== []) aria-invalid="true" @endif>
<span class="hint" id="max_views-hint">{{ __('public.new.max_views_hint') }}</span>
<x-field-error id="max_views-error" :messages="$messages('max_views')" />
</div>
<label class="check"><input type="checkbox" id="use-password" data-protect="password" disabled aria-controls="password-row">{{ __('public.new.fields.password') }}</label>
<div class="pw-fields" id="password-row" data-password-row hidden>
<label for="paste-password" class="sr-only">{{ __('public.new.fields.password') }}</label>
<input type="password" id="paste-password" data-password autocomplete="new-password" spellcheck="false" autocapitalize="off" autocorrect="off" maxlength="1024" aria-describedby="password-hint">
<label for="paste-password-repeat">{{ __('public.new.fields.passphrase_repeat') }}</label>
<input type="password" id="paste-password-repeat" data-password-repeat autocomplete="new-password" spellcheck="false" autocapitalize="off" autocorrect="off" maxlength="1024">
<span class="hint" id="password-hint">{{ __('public.new.password_hint') }}</span>
</div>
<label class="check" data-comments-row><input type="checkbox" name="comments_enabled" value="1" @checked($optComments)>{{ __('public.new.fields.comments_enabled') }}</label>
</div>
<p><button type="button" class="linkish" data-banner-insert data-banner-source="#title" data-banner-target="#content" hidden>[&nbsp;{{ __('public.new.banner') }}&nbsp;]</button></p>
<p class="hint">{{ __('public.new.limit_line', ['size' => Format::bytes($contentMax)]) }}</p>
@else
@unless ($optProtected)
<div class="field">
<label for="message">{{ __('public.edit.fields.message') }}</label>
<input type="text" id="message" name="message" value="{{ $values['message'] ?? '' }}" maxlength="200" autocomplete="off" dir="auto" @if ($messages('message') !== []) aria-invalid="true" aria-describedby="message-error" @endif>
<x-field-error id="message-error" :messages="$messages('message')" />
</div>
@endunless
<p class="hint">{{ __('public.edit.hint') }}</p>
@endunless
</div>
</div>
</details>
