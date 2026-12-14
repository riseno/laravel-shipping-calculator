use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // `organization_id` is 0 without the `organization` feature, so turning the feature on later
    // needs no migration.
    tx.schema()
        .create("shipping_zones", |table| {
            table.id();
            table.big_integer("organization_id").default(0);
            table.string("name");
            table.timestamps();
            table.index(["organization_id"]);
        })
        .await?;

    // `""` is any: every column `""` is everywhere. Values are stored upper case, postcodes
    // without spaces, so a shipment's address is matched by country first.
    tx.schema()
        .create("shipping_zone_areas", |table| {
            table.id();
            table.foreign_id("zone_id").references("shipping_zones").cascade_on_delete();
            table.big_integer("organization_id").default(0);
            table.string("country").length(2).default("");
            table.string("region").length(64).default("");
            table.string("postcode").length(32).default("");
            table.unique(["zone_id", "country", "region", "postcode"]);
            table.index(["organization_id", "country"]);
        })
        .await?;

    // `rule` is the tagged JSON of `RateRule`; optional money is two nullable columns, as
    // `table.money(..)` has no nullable form.
    tx.schema()
        .create("shipping_rates", |table| {
            table.id();
            table.foreign_id("zone_id").references("shipping_zones").cascade_on_delete();
            table.big_integer("organization_id").default(0);
            table.string("name");
            table.string("carrier").nullable();
            table.json("rule");
            table.big_integer("free_over_amount").nullable();
            table.string("free_over_currency").length(8).nullable();
            table.big_integer("handling_amount").nullable();
            table.string("handling_currency").length(8).nullable();
            table.big_integer("days").nullable();
            table.timestamps();
            table.index(["zone_id"]);
        })
        .await?;

    Ok(())
}
