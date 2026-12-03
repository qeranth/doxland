import { bindOneTimeCodes } from './account';
import { queryAll } from './dom';
import { bindRemainingCounters } from './remaining';
import { gateFor } from './submit-gate';

export function bindAdminForms(root: ParentNode): void {
    for (const form of queryAll(root, 'form', HTMLFormElement)) {
        if (form.method.toLowerCase() === 'post') {
            gateFor(form);
        }
    }
    bindOneTimeCodes(root);
    bindRemainingCounters(root, 'textarea[maxlength]');
}
