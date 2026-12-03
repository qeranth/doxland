@php
    $crewForm = $crewView ?? null;
    $crewDraft = isset($values) && is_array($values) ? $values : [];
    $crewValue = static fn (string $field, string $fallback): string => is_string(old($field)) ? old($field) : (is_string($crewDraft[$field] ?? null) ? $crewDraft[$field] : $fallback);
    $crewPolicy = $crewValue('join_policy', $crewForm?->policy ?? 'anyone');
@endphp
<div class="field">
<label for="crew-name">{{ __('community.crews.name') }}</label>
<input type="text" id="crew-name" name="name" required minlength="3" maxlength="40" autocomplete="off" dir="auto" value="{{ $crewValue('name', $crewForm?->name() ?? '') }}" @if ($errors->has('name')) aria-invalid="true" aria-describedby="crew-name-error" @endif>
<x-field-error id="crew-name-error" :messages="$errors->get('name')" />
</div>
@if ($crewForm === null || ($crewOwner ?? false) === true)
<div class="field">
<label for="crew-tag">{{ __('community.crews.tag') }}</label>
<input type="text" id="crew-tag" name="tag" required minlength="2" maxlength="5" pattern="[A-Za-z][A-Za-z0-9]{1,4}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" value="{{ $crewValue('tag', $crewForm?->tag() ?? '') }}" aria-describedby="crew-tag-hint @if ($errors->has('tag')) crew-tag-error @endif" @if ($errors->has('tag')) aria-invalid="true" @endif>
<span class="hint" id="crew-tag-hint">{{ __('community.crews.tag_hint') }}</span>
<x-field-error id="crew-tag-error" :messages="$errors->get('tag')" />
</div>
@endif
<div class="field">
<label for="crew-description">{{ __('community.crews.description') }}</label>
<textarea id="crew-description" name="description" rows="4" maxlength="500" dir="auto" data-remaining @if ($errors->has('description')) aria-invalid="true" aria-describedby="crew-description-error" @endif>
{{ $crewValue('description', $crewForm?->description() ?? '') }}</textarea>
<x-field-error id="crew-description-error" :messages="$errors->get('description')" />
</div>
<fieldset class="radios">
<legend>{{ __('community.crews.policy') }}</legend>
<label class="check"><input type="radio" name="join_policy" value="anyone" @checked($crewPolicy !== 'invite')>{{ __('community.crews.policy_anyone') }}</label>
<label class="check"><input type="radio" name="join_policy" value="invite" @checked($crewPolicy === 'invite')>{{ __('community.crews.policy_invite') }}</label>
</fieldset>
