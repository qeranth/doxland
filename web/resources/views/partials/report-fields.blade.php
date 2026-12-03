<fieldset class="radios" @if ($errors->has('reason')) aria-describedby="reason-error" @endif>
<legend>{{ __('public.report.reason') }}</legend>
@foreach ($reasons as $reportReason)
<label class="check"><input type="radio" name="reason" value="{{ $reportReason }}" required @checked(($draftReason ?? null) === $reportReason) @if ($loop->first) id="reason" @endif>{{ __('public.report.reasons.'.$reportReason) }}</label>
@endforeach
<x-field-error id="reason-error" :messages="$errors->get('reason')" />
</fieldset>
<div class="field">
<label for="details">{{ __('public.report.details') }}</label>
<textarea id="details" name="details" rows="5" maxlength="1000" data-remaining aria-describedby="details-hint @if ($errors->has('details')) details-error @endif" @if ($errors->has('details')) aria-invalid="true" @endif>
{{ $draftDetails ?? '' }}</textarea>
<span class="hint" id="details-hint">{{ __('public.report.hint') }} <a class="nowrap" href="{{ url('/rules') }}">[&nbsp;{{ __('public.report.rules_link') }}&nbsp;]</a></span>
<x-field-error id="details-error" :messages="$errors->get('details')" />
</div>
