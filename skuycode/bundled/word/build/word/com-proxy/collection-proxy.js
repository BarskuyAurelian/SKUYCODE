export class CollectionProxy {
    rawCollection;
    itemFactory;
    constructor(rawCollection, itemFactory) {
        this.rawCollection = rawCollection;
        this.itemFactory = itemFactory;
    }
    get count() {
        return this.rawCollection.Count;
    }
    item(index) {
        const raw = this.rawCollection.Item(index);
        return this.itemFactory(raw);
    }
}
//# sourceMappingURL=collection-proxy.js.map