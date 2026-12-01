import module from './quick_picker.wasm';
import { wasmPairing } from '../src/pairing.mjs';
import { wasmAdmission } from '../src/admission.mjs';
import { RelayObject as ShippingRelayObject } from '../src/worker.mjs';
import { lazyExports, wasmQuickPicker, wasmCatalogRange } from './picker.mjs';
import { wasmActivitySessions, wasmSnapshotRead } from './snapshot-read.mjs';
import { wasmCatalogOrder } from './catalog-order.mjs';
import { wasmProviderUnion } from './provider-union.mjs';
import { wasmSnapshotSanitizer } from './sanitize.mjs';
import { wasmSnapshotEquality } from './snapshot-equality.mjs';
import { wasmFocusedReading } from './reading.mjs';
import { wasmStarterPlan } from './starter.mjs';
import { wasmExpiryPolicy } from '../src/expiry.mjs';
import { wasmSessionAccess } from '../src/session-access.mjs';
import { wasmBudgetPolicy } from '../src/budget.mjs';
import { wasmActivityRegistration } from '../src/activity-registration.mjs';
import { wasmStarterSettlement } from '../src/starter-settlement.mjs';
import { wasmActivityDelivery } from '../src/activity-delivery.mjs';

export { default } from '../src/worker.mjs';
const getExports = lazyExports(module);
const quickPicker = wasmQuickPicker(module, getExports);
const pickerAction = (action, access, position, count, direction) =>
  getExports().picker_action(action, access, position, count, direction);
const snapshotSanitizer = wasmSnapshotSanitizer(getExports);
const snapshotEquality = wasmSnapshotEquality(getExports);
const readingPolicy = wasmFocusedReading(getExports);
const snapshotRead = wasmSnapshotRead(getExports);
const expiryPolicy = wasmExpiryPolicy(getExports);
const pairing = wasmPairing(getExports);
const sessionAccess = wasmSessionAccess(getExports);
const budgetPolicy = wasmBudgetPolicy(getExports);
const activityRegistration = wasmActivityRegistration(getExports);
const activityDelivery = wasmActivityDelivery(getExports);
let revisionBuffer;
function renameRevision(floor, own, siblings) {
  if (!Number.isFinite(floor) || !Number.isFinite(own) || siblings.length > 32) return undefined;
  const api = getExports();
  if (!revisionBuffer || revisionBuffer.buffer !== api.memory.buffer) {
    revisionBuffer = new Float64Array(api.memory.buffer, api.device_revision_buffer(), 32);
  }
  for (let i = 0; i < siblings.length; i++) {
    if (!Number.isFinite(siblings[i])) return undefined;
    revisionBuffer[i] = siblings[i];
  }
  return api.device_rename_revision(floor, own, siblings.length);
}
export class RelayObject extends ShippingRelayObject {
  constructor(ctx, env) {
    super(ctx, env, budgetPolicy, sessionAccess, expiryPolicy, wasmAdmission(module));
    this.relay.pairing = pairing;
    this.relay.renameRevision = renameRevision;
    this.relay.snapshotSanitizer = snapshotSanitizer;
    this.relay.snapshotEquality = snapshotEquality;
    this.relay.providerUnion = wasmProviderUnion(getExports);
    this.relay.readingPolicy = readingPolicy;
    this.relay.quickPicker = quickPicker;
    this.relay.pickerAction = pickerAction;
    this.relay.catalogRange = Object.assign(wasmCatalogRange(getExports), {order: wasmCatalogOrder(getExports)});
    this.relay.activityDelivery = activityDelivery;
    this.relay.activityRegistration = activityRegistration;
    this.relay.deviceReport = (changed, received, seen, previousWindow, nextWindow, now) => {
      // Unusual legacy values keep the original JavaScript coercion.
      if (typeof received !== 'number' || typeof seen !== 'number' || typeof previousWindow !== 'number') return undefined;
      return getExports().device_report(changed, received, seen, previousWindow, nextWindow, now);
    };
    this.relay.activitySessions = wasmActivitySessions(getExports);
    if (env.CODERIM_RUST_PUSH_STARTER === '1') {
      this.relay.starterPlan = wasmStarterPlan(getExports);
      this.relay.starterSettlement = wasmStarterSettlement(getExports);
    }
    if (env.CODERIM_RUST_SNAPSHOT_READ === '1') this.relay.snapshotRead = snapshotRead;
  }
}
