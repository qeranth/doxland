<form method="post" action="{{ $action }}" class="pform">
@csrf
<x-form-token :token="$token" />
<div class="fields">
<label for="title">{{ __('account.collections.fields.title') }}</label>
<div class="ctl">
<input type="text" id="title" name="title" value="{{ $values['title'] ?? '' }}" required maxlength="120" autocomplete="off" dir="auto" @if ($errors->has('title')) aria-invalid="true" aria-describedby="title-error" @endif>
<x-field-error id="title-error" :messages="$errors->get('title')" />
</div>
<label for="description">{{ __('account.collections.fields.description') }}</label>
<div class="ctl">
<textarea id="description" name="description" rows="5" maxlength="1000" data-remaining dir="auto" aria-describedby="description-hint @if ($errors->has('description')) description-error @endif" @if ($errors->has('description')) aria-invalid="true" @endif>
{{ $values['description'] ?? '' }}</textarea>
<x-field-error id="description-error" :messages="$errors->get('description')" />
<span class="hint" id="description-hint">{{ __('account.collections.description_hint') }}</span>
</div>
<label for="visibility">{{ __('account.collections.fields.visibility') }}</label>
<div class="ctl">
<span class="select"><select id="visibility" name="visibility" aria-describedby="visibility-hint @if ($errors->has('visibility')) visibility-error @endif" @if ($errors->has('visibility')) aria-invalid="true" @endif>
@foreach ($visibilities as $visibility)
<option value="{{ $visibility }}" @selected(($values['visibility'] ?? 'private') === $visibility)>{{ __('public.visibility.'.$visibility) }}</option>
@endforeach
</select></span>
<x-field-error id="visibility-error" :messages="$errors->get('visibility')" />
<span class="hint" id="visibility-hint">{{ __('public.collections.visibility_hint') }}</span>
</div>
<div class="after acts"><x-button primary>{{ $submit }}</x-button></div>
</div>
</form>
